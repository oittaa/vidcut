use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::export::{EncoderChoice, ExportSettings};
use crate::looks::{LookKind, SubtitleLook, TitleLook};
use crate::model::{
    AdaptiveMode, Appearance, ApplyMode, BackgroundFill, BlendMode, BlurClipping, BlurFilter,
    Border, BorderLevel, CellShape, CircleShape, ColorType, CompositeMode, Connect, CurvePoint,
    DuckDetect, DynamicZoom, Ease, EbuLevel, EffectMaskShape, EffectType, EffectValue, FillMethod,
    FilterMethod, FindModel, FindValues, FitCharacters, GeneratorKind, GlowAlpha, GlowFraming,
    GlowOutput, Grade, GradeKeyKind, GradeWindow, GradientRepeat, GradientStop, GradientType,
    GrainComposite, GrainPreset, Handle, ImageEdges, ImageSampling, InterpolationSpace, JoinStyle,
    LowerThirdLine, MandelbrotGradient, MappingLevel, MappingType, MarkPart, MaskChannel,
    MergeEdges, MergeOperator, Node, NoiseColoring, NumberConnect, PaintMode, PathBend, PathCenter,
    PathSample, PatternChannel, PictureTool, PictureTransition, PivotType, Place, PlasmaOperation,
    ReferenceTime, RotationOrder, ShadingMapping, SortBy, Stabilization, StabilizeMode,
    Stabilizing, SubPixel, Subject, SubtitleStyle, TextLayout, TitleAlign, TitleAnchor, TitleKind,
    TitleStyle, ToolType, TrackClip, TrackWay, TrackerMerge, TrackerOperation, TransformGamma,
    TransformGamutMapping, TransformSpace, TransformToneMapping, VersionKind, VignetteMode,
    VignetteShape, WindowFind, WindowKind, WindowMethod, WindowTrack, ZoomBox,
};
use crate::ops::{Edge, MoveMode};
use crate::time::{DurationSpec, RangeSpec, Rational, TimeSpec};

pub type ClipRef = String;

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
        /// bundle folder. A file vidcut wrote of its whole timeline gives the
        /// project it holds, and takes no format. Another editor's timeline
        /// is imported. Without a format, the project then takes the file's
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
        matte: Option<crate::model::Matte>,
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
        sync: crate::model::AngleSync,
        /// Use each whole file. Its marks only line it up.
        #[serde(default)]
        full_extents: bool,
        /// Line up as `multicam.create` does: by sound, each channel of each
        /// sound stream of a file with each channel of the other file. The
        /// loudest match counts; at about the same level, the larger shift.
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
        sync: crate::model::AngleSync,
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
        rows: Option<Vec<crate::model::GroupRow>>,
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
        sync: crate::model::AngleSync,
        /// Use each whole file. Its marks only line it up.
        #[serde(default)]
        full_extents: bool,
        /// Default: `Multicam Clip` and a number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Into this bin (default: the top level).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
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
        tracks: crate::model::AngleTracks,
    },
    /// Show another angle in parts of multicam clips, with no cut: the parts
    /// in `clips` and the parts linked to them, else the parts at `at`. Parts
    /// on locked tracks do not change. Returns the `clips` that changed.
    #[serde(rename = "multicam.switch")]
    MulticamSwitch {
        angle: crate::model::AngleChoice,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clips: Vec<ClipRef>,
        /// Without `clips`. Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// `both`, `video` or `audio`, as in `multicam.cut`.
        #[serde(default)]
        tracks: crate::model::AngleTracks,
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
        rows: Vec<crate::model::GroupRow>,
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
    MediaRemove { media: String },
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
        /// Default: `parakeet-ultra`.
        #[serde(default)]
        model: Option<SpeechModel>,
        /// A transcribe.cpp GGUF model file to use instead of `model`'s.
        #[serde(default)]
        model_file: Option<PathBuf>,
        /// A Silero VAD model file (GGUF, or whisper.cpp's `.bin`) to find
        /// the speech with, instead of the one built into vidcut.
        #[serde(default)]
        vad_file: Option<PathBuf>,
        /// The language spoken, as a code such as `en` or `fi`. Default: the
        /// model tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// Download the model files this computer doesn't have yet from
        /// Hugging Face, each checked against its SHA-256. Without it, a
        /// missing file is an error that says what would be downloaded.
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
        /// Give each word its speaker. On this computer, in English and
        /// Chinese MOSS-Transcribe-Diarize tells them apart, else NVIDIA's
        /// Sortformer, in each file; with `xai`, one numbering across every
        /// file heard; with `google`, the same as far as its limit
        /// (`models.list`), past that this computer's. The project names them
        /// (`speakers.set`).
        #[serde(default)]
        speakers: bool,
        /// With `speakers` on this computer, the model that tells them
        /// apart: `moss` (English and Chinese), `sortformer` (any
        /// language, up to 4), or `auto`, by the language (the default).
        #[serde(default)]
        speaker_model: SpeakerModel,
        /// With the `xai` or `google` model: send the audio to that company.
        /// Without it nothing is uploaded, and the error gives the
        /// duration, the size and the estimated cost.
        #[serde(default)]
        send: bool,
        /// xAI's options, for the `xai` model.
        #[serde(default)]
        xai: Option<XaiOptions>,
        /// Gemini's options, for the `google` model.
        #[serde(default)]
        google: Option<GoogleOptions>,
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
    /// Set the Clip Color, the camera name, Date Created, the scene, shot and
    /// take, the comment, the Input Color Space, the Input LUT and the Super
    /// Scale of media items. Their clips show the Clip Color unless they have
    /// their own.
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
        color_space: Option<crate::model::ColorSpace>,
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
        alpha_mode: Option<crate::model::AlphaMode>,
        /// Upscale on or off. Where its pictures are enlarged, they get
        /// the upscaler that `upscaler` names, as much as they need, up to 4
        /// times their source.
        #[serde(default)]
        upscale: Option<bool>,
        /// The detail of the classic upscaler: `low`, `medium` or `high`.
        #[serde(default)]
        sharpness: Option<crate::model::Sharpness>,
        /// The upscaler: `project` (the default: the upscaler
        /// of the project settings), `macos` (macOS 26 and later, called AI
        /// there), `ai_slow`, `ai_fast` or `classic`. `ai_slow` and `ai_fast`
        /// are off on macOS.
        /// Where a picture needs enlarging, the viewer and an export refuse
        /// `ai_slow` for HDR media in an HDR timeline, and `macos` for
        /// pictures over 1920x1080 or without macOS 26.
        #[serde(default)]
        upscaler: Option<crate::model::MediaUpscaler>,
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
    /// Media tab: the In and Out of its own timeline. Without `part`, the
    /// mark is for the video and the audio.
    #[serde(rename = "media.marks.set")]
    MediaMarksSet {
        /// Media id (`m1`). Omitted when `compound` is set.
        #[serde(default)]
        media: String,
        /// A compound clip of the Media tab, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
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
    /// of the Media tab.
    #[serde(rename = "media.marks.clear")]
    MediaMarksClear {
        /// Media id (`m1`). Omitted when `compound` is set.
        #[serde(default)]
        media: String,
        /// A compound clip of the Media tab, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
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
    /// `angle`.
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
        /// Default: `parakeet-ultra`.
        #[serde(default)]
        model: Option<SpeechModel>,
        /// A transcribe.cpp GGUF model file to use instead of `model`'s.
        #[serde(default)]
        model_file: Option<PathBuf>,
        /// A Silero VAD model file (GGUF, or whisper.cpp's `.bin`) to find
        /// the speech with, instead of the one built into vidcut.
        #[serde(default)]
        vad_file: Option<PathBuf>,
        /// The language spoken, as a code such as `en` or `fi`. Default: the
        /// model tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// Download the model files this computer doesn't have yet from
        /// Hugging Face, each checked against its SHA-256. Without it, a
        /// missing file is an error that says what would be downloaded.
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
        /// Give each word its speaker. On this computer, in English and
        /// Chinese MOSS-Transcribe-Diarize tells them apart, else NVIDIA's
        /// Sortformer, in each file; with `xai`, one numbering across every
        /// file heard; with `google`, the same as far as its limit
        /// (`models.list`), past that this computer's. The project names them
        /// (`speakers.set`).
        #[serde(default)]
        speakers: bool,
        /// With `speakers` on this computer, the model that tells them
        /// apart: `moss` (English and Chinese), `sortformer` (any
        /// language, up to 4), or `auto`, by the language (the default).
        #[serde(default)]
        speaker_model: SpeakerModel,
        /// With the `xai` or `google` model: send the audio to that company.
        /// Without it nothing is uploaded, and the error gives the
        /// duration, the size and the estimated cost.
        #[serde(default)]
        send: bool,
        /// xAI's options, for the `xai` model.
        #[serde(default)]
        xai: Option<XaiOptions>,
        /// Gemini's options, for the `google` model.
        #[serde(default)]
        google: Option<GoogleOptions>,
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
        /// Download the model of the Process of a smooth cut, if this
        /// computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Sets the type of the picture transition on the edit of `track`
    /// (default V1) nearest `at` (default: the playhead). The length stays.
    /// Any type can become any other: a cross dissolve, a dip to color, an
    /// edge wipe, a smooth cut, a push or a slide.
    #[serde(rename = "edit.transition")]
    EditTransition {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        transition: PictureTransition,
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
    /// Delete a range on every unlocked track; ripples unless `lift` or
    /// Ripple On is off. When the ripple moves the playhead, returns the
    /// new `playhead`. When the timeline In and Out mark the range, they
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
    /// (`overwrite`). `to` is where the first clip starts, in the timeline as
    /// it is before the move; `track` moves them to another track (the next
    /// new track is made). Each linked clip moves by the same count of tracks
    /// of its own kind. A linked clip on a locked track stays. Only V1
    /// inserts; elsewhere clips overwrite. With Ripple On, V1 closes where
    /// its clips were, and a move past the end of V1 goes to that end.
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
        /// they go to `to` also past the end of V1.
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
    /// Add a take to a take selector: media or a compound clip of the Media
    /// Pool. A clip that is not a take selector becomes one. The new take
    /// goes in use, as with `take.select`. A picture with a linked sound
    /// clip takes no media with no sound. It takes a compound clip with no
    /// sound. The media of a take has each audio stream and channel that its
    /// sound clips use. Returns its number as `take`.
    #[serde(rename = "take.add")]
    TakeAdd {
        clip: ClipRef,
        /// Media id (`m1`). Not with `compound`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        media: String,
        /// A compound clip of the Media Pool, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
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
    /// one frame short of a clip that does not touch it, and at the
    /// timeline's start.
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
    /// With `cues` instead (`q3`, or `S1@15s`): those cues with their
    /// subtitle tracks, as `cues`.
    #[serde(rename = "edit.copy")]
    EditCopy {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        cues: Option<OneOrMany<String>>,
    },
    /// Cut clips (Ctrl+X): copy, then delete them as `edit.delete` does. When
    /// the ripple moves the playhead, returns the new `playhead`. With
    /// `range` instead of `clips`: copy the parts in that range, then take
    /// them out of every unlocked track and leave a gap (Cut in the
    /// Transcription window). With `cues` instead (`q3`, or `S1@15s`): copy
    /// those cues with their subtitle tracks, as `cues`, then delete them and
    /// leave a gap.
    #[serde(rename = "edit.cut")]
    EditCut {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        cues: Option<OneOrMany<String>>,
        /// With `clips`: leave a gap, with no ripple (Ctrl+X on the Edit
        /// page).
        #[serde(default)]
        lift: bool,
        /// With `clips`: ripple the tracks as `edit.delete` with `across`
        /// does (Ripple Cut on the Edit page).
        #[serde(default)]
        across: bool,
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
        compounds: Vec<crate::model::Compound>,
        #[serde(default)]
        cues: Option<Vec<crate::model::TrackCue>>,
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
        format: Option<crate::model::TrackFormat>,
        /// Bus Outputs: the buses of the open timeline that an audio track
        /// outputs to (`B1`), at most 10. An empty list outputs to none,
        /// and the track is heard only through its sends.
        #[serde(default)]
        outputs: Option<Vec<String>>,
        /// Effects In: the inserts of an audio track are heard. Off, each
        /// one keeps its settings, and the sound passes as it is.
        #[serde(default)]
        effects_in: Option<bool>,
        /// The effects on the inserts of an audio track, in place of the
        /// ones it has: at most 6, in the order that they run.
        #[serde(default)]
        inserts: Option<Vec<crate::model::Insert>>,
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
    /// its pan into them, the audio tracks that output to it, the audio
    /// tracks that send to it, and its VCA.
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
        format: Option<crate::model::TrackFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Change a bus of the open timeline: its name, its format, its fader,
    /// its mute, the buses it outputs to, and its pan into them.
    #[serde(rename = "bus.set")]
    BusSet {
        /// The id of the bus (`B1`).
        bus: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Its channels, as the type of an audio track.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<crate::model::TrackFormat>,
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
    },
    /// Delete Bus: remove a bus of the open timeline. The tracks and buses
    /// that output to it lose that output, and the tracks lose their sends
    /// to it. The other buses keep their ids. `B1` cannot be removed.
    #[serde(rename = "bus.remove")]
    BusRemove {
        /// The id of the bus (`B1`).
        bus: String,
    },
    /// Add a Bus Send to an audio track of the open timeline: its sound to
    /// one more bus, at a level and a pan of its own. A track has 10 sends
    /// at most, one to each bus at most, and none to a bus that it outputs
    /// to. A new send is at -inf, at the middle, after the fader, not
    /// muted.
    #[serde(rename = "send.add")]
    SendAdd {
        /// The audio track (`A1`).
        track: String,
        /// The bus that the send goes to (`B2`).
        bus: String,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent. Left out, -100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track has a pan. Left out, 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the track. Left out, it takes the sound after them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
    },
    /// Change a Bus Send of an audio track: its level, its pan, Pre and
    /// Mute.
    #[serde(rename = "send.set")]
    SendSet {
        /// The audio track (`A1`).
        track: String,
        /// The bus of the send (`B2`).
        bus: String,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track has a pan.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the track. A solo of another track does not silence it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
        /// Mute: the send is silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mute: Option<bool>,
    },
    /// Remove a Bus Send of an audio track.
    #[serde(rename = "send.remove")]
    SendRemove {
        /// The audio track (`A1`).
        track: String,
        /// The bus of the send (`B2`).
        bus: String,
    },
    /// Add an effect to the inserts of the Mixer strip of an audio track,
    /// with its usual values and its switch on. A track has 6 inserts at
    /// most. They run in their order, after the Dialogue Leveler of the
    /// track and before its Dynamics.
    #[serde(rename = "insert.add")]
    InsertAdd {
        /// The audio track (`A1`).
        track: String,
        /// The effect.
        effect: crate::model::InsertEffect,
        /// The catalog id or name of an audio plugin when `effect` is
        /// `plugin`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<String>,
        /// The format of the audio plugin (`vst3`, `au` or `clap`) to
        /// disambiguate or add an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<crate::model::PluginFormat>,
        /// Optional display name when adding an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The number of the new insert, from 1. The inserts from there on
        /// move down by one. Left out, after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// Change an insert of an audio track: its switch, its settings, or
    /// its effect.
    #[serde(rename = "insert.set")]
    InsertSet {
        /// The audio track (`A1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
        /// The switch. Off keeps the settings, and the sound passes as it
        /// is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        /// Replace the effect with this one, with its usual values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effect: Option<crate::model::InsertEffect>,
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
    /// Remove an insert of an audio track. The inserts after it move up by
    /// one.
    #[serde(rename = "insert.remove")]
    InsertRemove {
        /// The audio track (`A1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
    },
    /// Move an insert to another place on its track, or to another audio
    /// track, with its settings. The inserts after each place move up or
    /// down by one.
    #[serde(rename = "insert.move")]
    InsertMove {
        /// The audio track (`A1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
        /// The track that it goes to (`A2`). Left out, its own track.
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
    /// The automation of the audio tracks of the open timeline: the points
    /// of the fader, the pan and the mute of each track, with their frames
    /// and values.
    #[serde(rename = "automation.list")]
    AutomationList {
        /// The audio track (`A1`). Left out, each audio track.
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
    /// Add a point to the automation of an audio track, as Alt+click on
    /// its line does. A point already on that frame takes the value. With
    /// its first point, the control follows its points: in playback, in
    /// the export and in the Mixer. Returns the point.
    #[serde(rename = "automation.add")]
    AutomationAdd {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
        /// The time of the point. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The value: dB for the fader, from -100 to 10, the pan from -100
        /// to 100, and 1 (muted) or 0 for the mute. Left out, the value of
        /// the control at that time.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
    },
    /// Change the points of automation of an audio track at the times
    /// `at`: their value, or `by` an amount, or `travel` on the scale of
    /// the control, or move them `shift` frames, or move one point `to` a
    /// time between the points before and after it.
    #[serde(rename = "automation.set")]
    AutomationSet {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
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
    /// Remove points of automation of an audio track: those at the times
    /// `at`, those in `range`, or all points of the control. Without
    /// points, the control has its own value again.
    #[serde(rename = "automation.remove")]
    AutomationRemove {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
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
    /// Nudge a range of the automation of an audio track and the points
    /// in it, as , and . do. A point that the range gets to moves with it
    /// from the next frame. A point never lands on another point: it
    /// pushes it. The nudge stops at frame 0. Returns the moved range
    /// (`from`, `to`).
    #[serde(rename = "automation.nudge")]
    AutomationNudge {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
        /// The range.
        range: RangeSpec,
        /// The frames to move, later when positive.
        by: i64,
    },
    /// Trim the line of the fader or the pan of an audio track over a
    /// range, as a drag of the line in a range selection does. The points
    /// in the range take `by` or `travel`. Points at its start and its end keep the
    /// values of the line there, and points one frame inside them take
    /// the change.
    #[serde(rename = "automation.trim")]
    AutomationTrim {
        /// The audio track (`A1`).
        track: String,
        /// The control: `fader` or `pan`.
        param: crate::automation::Param,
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
    /// Draw points of automation of an audio track, as the Pencil does.
    /// The points from the first to the last drawn frame go, and the
    /// drawn points take their place.
    #[serde(rename = "automation.draw")]
    AutomationDraw {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
        /// The drawn points, in any order. Of two points on one frame, the
        /// later one stays.
        points: Vec<crate::automation::Point>,
    },
    /// Copy points of automation of an audio track, as Ctrl+C does: the
    /// points of each control in `range`, with the values of the line at
    /// its start and its end, or the points of `param` at the times `at`.
    /// Without both, all points of `param`. Returns the `track` and the copy (`automation`), with its
    /// frames from its start. The GUI keeps the copy for
    /// `automation.paste`.
    #[serde(rename = "automation.copy")]
    AutomationCopy {
        /// The audio track (`A1`).
        track: String,
        /// The control that the row shows.
        param: crate::automation::Param,
        /// The times of the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// A range of the line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Cut points of automation of an audio track, as Ctrl+X does: copy
    /// them as `automation.copy` does, then remove them as
    /// `automation.remove` does.
    #[serde(rename = "automation.cut")]
    AutomationCut {
        /// The audio track (`A1`).
        track: String,
        /// The control.
        param: crate::automation::Param,
        /// The times of the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// A range of the line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Paste copied automation on an audio track, as Ctrl+V does. It
    /// writes only one control: the one that the row of the track shows.
    /// The points from the first to the last pasted frame go, and the
    /// pasted points take their place. A point one frame before them and one
    /// frame after them keeps the line there. Returns the first and the
    /// last pasted frame.
    #[serde(rename = "automation.paste")]
    AutomationPaste {
        /// The audio track (`A1`).
        track: String,
        /// The time of the start of the copy. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The control to write. Left out, the control that the row
        /// showed at the copy. A copy with no points of it is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        param: Option<crate::automation::Param>,
        /// The copy, as `automation.copy` gives it. Left out, the GUI's
        /// clipboard.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation: Option<crate::automation::CopiedLine>,
    },
    /// Record a pass of automation: the moves of the controls of audio
    /// tracks while the timeline played, as the project's Mode, Touch, On
    /// Stop and Enables write them. The Automation button must be on.
    /// Returns the frames that each control wrote, `to` left out when it
    /// wrote to the end.
    #[serde(rename = "automation.record")]
    AutomationRecord {
        /// The frame where the pass stopped. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop: Option<TimeSpec>,
        /// The controls that the pass moved.
        moves: Vec<crate::automation::Move>,
    },
    /// Clear Track Automation: remove all points of automation of an audio
    /// track.
    #[serde(rename = "automation.clear")]
    AutomationClear {
        /// The audio track (`A1`).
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
    /// with its id, name, fader, mute, solo, the VCA it is on, and its
    /// members.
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
    /// Change a VCA of the open timeline: its fader, its mute and its solo.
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
        retime: Option<crate::model::ClipRetime>,
        /// Render Cache: `auto` follows the mode of the project, and `on`
        /// renders the clips in both modes. `off` keeps their slow media and
        /// AI Upscale out of both.
        #[serde(default)]
        render_cache: Option<crate::model::ClipCache>,
        /// Elastic Wave: how the sound plays the speed keyframes. `off`
        /// plays the sound at 100%. `voice` is for speech and singing, and
        /// `general_purpose` for music and effects: both keep the pitch.
        /// `varispeed` changes the pitch with the speed. A picture clip
        /// passes it to its linked sound clips.
        #[serde(default)]
        elastic_wave: Option<crate::model::ElasticWave>,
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
        copied: Option<Vec<crate::model::TrackClip>>,
        attributes: Vec<ClipAttribute>,
        /// Where the keyframes go in each clip. Default: `maintain`.
        #[serde(default)]
        keyframes: KeyTiming,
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
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        param: KeyParam,
        #[serde(default)]
        frames: Option<OneOrMany<i64>>,
        #[serde(default)]
        at: Option<OneOrMany<TimeSpec>>,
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
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        param: KeyParam,
        #[serde(default)]
        frames: Option<OneOrMany<i64>>,
        #[serde(default)]
        at: Option<OneOrMany<TimeSpec>>,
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
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        param: KeyParam,
        #[serde(default)]
        frames: Option<OneOrMany<i64>>,
        #[serde(default)]
        at: Option<OneOrMany<TimeSpec>>,
    },
    /// Copy keyframes of `clip` (Ctrl+C in the Keyframes tab): returns them
    /// as `keyframes`, ready for `keyframes.paste`. The GUI also keeps them
    /// on its clipboard. Without `keys`, every keyframe of the clip.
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
    /// Shape Box: stretch keyframes of `clip`. `time` moves each one away
    /// from the timeline frame `about` by the factor `by`, to the nearest
    /// frame. `value` moves each value away from `about` by `by`, within
    /// the limits of the value. The handles stretch with them. One of
    /// them needs a `by` other than 1. Two keyframes of a value cannot land
    /// on one frame. A keyframe takes the place of a keyframe on its new
    /// frame. A value with two numbers takes no `value`. A stretched
    /// keyframe loses its step, and a repeat that starts or ends on one
    /// goes. `keys` picks as in `keyframes.copy`. Without `keys`, every
    /// keyframe of the clip. Returns the `keyframes` with their clip, value
    /// and source frame.
    #[serde(rename = "keyframes.scale")]
    KeyframesScale {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        #[serde(default)]
        time: Option<KeyScale>,
        #[serde(default)]
        value: Option<KeyScale>,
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
        /// frame on the timeline (or relative to clip start when `0f`).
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
        /// Default: `parakeet-ultra`.
        #[serde(default)]
        model: Option<SpeechModel>,
        /// A transcribe.cpp GGUF model file to use instead of `model`'s.
        #[serde(default)]
        model_file: Option<PathBuf>,
        /// A Silero VAD model file (GGUF, or whisper.cpp's `.bin`) to find
        /// the speech with, instead of the one built into vidcut.
        #[serde(default)]
        vad_file: Option<PathBuf>,
        /// The language spoken, as a code such as `en` or `fi`. Default: the
        /// model tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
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
        /// Download what this computer doesn't have yet: transcribe.cpp's
        /// library, Silero VAD and the model, each checked against its
        /// SHA-256. Without it, a missing one is an error that says what
        /// would be downloaded.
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
        /// Give each word its speaker. On this computer, in English and
        /// Chinese MOSS-Transcribe-Diarize tells them apart, else NVIDIA's
        /// Sortformer, in each file; with `xai`, one numbering across every
        /// file heard; with `google`, the same as far as its limit
        /// (`models.list`), past that this computer's. The project names them
        /// (`speakers.set`).
        #[serde(default)]
        speakers: bool,
        /// With `speakers` on this computer, the model that tells them
        /// apart: `moss` (English and Chinese), `sortformer` (any
        /// language, up to 4), or `auto`, by the language (the default).
        #[serde(default)]
        speaker_model: SpeakerModel,
        /// With the `xai` or `google` model: send the audio to that company.
        /// Without it nothing is uploaded, and the error gives the
        /// duration, the size and the estimated cost.
        #[serde(default)]
        send: bool,
        /// xAI's options, for the `xai` model.
        #[serde(default)]
        xai: Option<XaiOptions>,
        /// Gemini's options, for the `google` model.
        #[serde(default)]
        google: Option<GoogleOptions>,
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
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        kind: Option<TitleKind>,
        #[serde(default)]
        align: Option<TitleAlign>,
        /// The point that goes to its `position`, as in `titles.add`. On a
        /// lower third, this is the lower line's, or the one that `line` names.
        #[serde(default)]
        anchor: Option<TitleAnchor>,
        #[serde(default)]
        style: Option<TitleStyle>,
        /// `[x, y]` as fractions of the picture, from -4 to 4 across and
        /// from -3 to 5 down, or `[]` for the kind's usual place.
        #[serde(default)]
        position: Option<Vec<f64>>,
        /// How much larger its text is drawn, from 1/4 to 4: one number for
        /// both ways, or `[x, y]` across and down. 1 for the usual size.
        #[serde(default)]
        zoom: Option<OneOrMany<f64>>,
        /// The Zoom link: on or off. Off, Zoom X and Zoom Y change apart in
        /// the Title section. It changes no zoom.
        #[serde(default)]
        zoom_link: Option<bool>,
        /// Degrees turned counterclockwise; 0 for none.
        #[serde(default)]
        rotation: Option<f64>,
        /// A title look's name, built in or yours (`looks.list`). Its
        /// opacity goes to the clip's Composite.
        #[serde(default)]
        look: Option<String>,
        /// The line of a lower third that takes `anchor`, `position`, `zoom`,
        /// `zoom_link` and `rotation`. The two lines then go apart. Without it, the two
        /// lines take `position`, `zoom` and `rotation` together until they
        /// go apart, then the lower line alone. Not with `kind` or `look`.
        #[serde(default)]
        line: Option<LowerThirdLine>,
        /// The frame of a value with keyframes: the new number goes on a
        /// keyframe there. Usual: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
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
        /// Where the middle of the whole picture goes before the zoom and
        /// the rotation, `[x, y]`, each from -3.5 to 4.5, or `[]` for the
        /// middle of the frame, `[0.5, 0.5]`. Each 1 from there moves the
        /// picture by its own width or height as its scaling maps it, before
        /// the zoom, with Y down.
        #[serde(default)]
        position: Option<Vec<f64>>,
        /// How much larger it is drawn about its anchor, from 0 to 100: one
        /// number for both ways, or `[x, y]` across and down. 1 for its
        /// usual size.
        #[serde(default)]
        zoom: Option<OneOrMany<f64>>,
        /// The Zoom link: on or off. Off, Zoom X and Zoom Y change apart in
        /// the Inspector. It changes no zoom.
        #[serde(default)]
        zoom_link: Option<bool>,
        /// Degrees turned counterclockwise about its anchor, from -100000
        /// to 100000; 0 for none.
        #[serde(default)]
        rotation: Option<f64>,
        /// The point of the picture that the zoom and the rotation work
        /// about, `[x, y]` as fractions of the picture from its top left, as
        /// it shows after the flips, each from -3.5 to 4.5, or `[]` for the
        /// middle.
        #[serde(default)]
        anchor: Option<Vec<f64>>,
        /// Pitch about the middle of the picture, in its own axes, before
        /// the zoom and the rotation, from -1.5 to 1.5. Positive puts the
        /// top farther away. 0 for none.
        #[serde(default)]
        pitch: Option<f64>,
        /// Yaw about the middle of the picture, in its own axes, before
        /// the zoom and the rotation, from -1.5 to 1.5. Positive puts the
        /// left closer. 0 for none.
        #[serde(default)]
        yaw: Option<f64>,
        /// Mirrored left to right.
        #[serde(default)]
        flip_horizontal: Option<bool>,
        /// Mirrored top to bottom.
        #[serde(default)]
        flip_vertical: Option<bool>,
        /// True turns the transform off: the position, zoom, rotation,
        /// anchor, pitch, yaw and flips stay and do nothing. False turns
        /// it on again.
        #[serde(default)]
        transform_off: Option<bool>,
        /// True turns the crop off: the crop and its softness stay and do
        /// nothing. False turns it on again.
        #[serde(default)]
        crop_off: Option<bool>,
        /// What is cut off its left side, as a fraction of its width, from
        /// 0 to 1. When it meets `crop_right`, the picture does not show.
        #[serde(default)]
        crop_left: Option<f64>,
        /// What is cut off its right side, as a fraction of its width.
        #[serde(default)]
        crop_right: Option<f64>,
        /// What is cut off its top, as a fraction of its height, from 0 to
        /// 1. When it meets `crop_bottom`, the picture does not show.
        #[serde(default)]
        crop_top: Option<f64>,
        /// What is cut off its bottom, as a fraction of its height.
        #[serde(default)]
        crop_bottom: Option<f64>,
        /// How soft the edges of the crop are, from -100 to 100; 0 for
        /// hard edges. Above 0, each cropped edge fades out over what it
        /// cuts off. Below 0, all four edges fade in over the picture.
        #[serde(default)]
        crop_softness: Option<f64>,
        /// How it mixes with the tracks below; `normal` for its usual mix.
        #[serde(default)]
        composite_mode: Option<CompositeMode>,
        /// How much of it shows over the tracks below, from 0 (none) to 1
        /// (all of it).
        #[serde(default)]
        opacity: Option<f64>,
        /// How it goes into the frame before its crop and its transform:
        /// `project` (the scaling of the timeline), `crop` (at its own
        /// size), `fit`, `fill` or `stretch`.
        #[serde(default)]
        scaling: Option<crate::model::ClipScaling>,
        /// Where a change of a value that has keyframes goes, as a
        /// keyframe: the playhead by default (decision D75). A value with
        /// no keyframes ignores it.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// A slow push or pull and pan across the clip, from a start box to
        /// an end box; null takes it off. `{}` turns it on as it starts.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dynamic_zoom: Option<Option<DynamicZoomSet>>,
        /// The values of the stabilization and its switch. A new value
        /// changes the picture only when `picture.stabilize` runs again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stabilization: Option<StabilizationSet>,
        /// Follow a tracked motion path on another clip; null takes it off.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        follow: Option<Option<Box<PathFollowSet>>>,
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
    /// Put clips' pictures back at their usual values: the `transform`
    /// (position, zoom, rotation, anchor, pitch, yaw and flips), the `crop`
    /// (its sides and softness), the `dynamic_zoom`, the `composite` (the
    /// composite mode and the opacity), the `stabilization` (its values and
    /// its correction), or all of them when no `tool` is given. Their
    /// effects, compositions, grades and Input Sizing stay. `composition`
    /// takes off the composition with the motion paths of its trackers, and
    /// each picture comes as it is.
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
    /// format-specific development parameters.
    #[serde(rename = "raw.set")]
    RawSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(flatten)]
        raw: Box<crate::camera_raw::ClipCameraRaw>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The timeline grade of the open timeline, in place of clips.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The timeline grade of the open timeline, in place of clips.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The timeline grade of the open timeline, in place of clips.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        op: crate::model::QualifierPickOp,
    },
    /// Add a corrector to the grade of a clip, or with `timeline` to the
    /// timeline grade, as `add` says. Then the nodes get new numbers, as
    /// `made` of a link says. Returns the `node` number of the new node.
    #[serde(rename = "grade.add")]
    GradeAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
        node: u32,
    },
    /// Add an Alpha Output to the grade of a clip (Add Alpha Output). Then
    /// `grade.connect` with `node` 0 and `input` 1 links a key or a picture
    /// to it. A grade with an Alpha Output is an error.
    #[serde(rename = "grade.alpha.add")]
    GradeAlphaAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
    },
    /// Remove the Alpha Output of the grade of a clip, with its link
    /// (Remove Alpha Output). A grade with no Alpha Output is an error.
    #[serde(rename = "grade.alpha.remove")]
    GradeAlphaRemove {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
    },
    /// Copy the settings of a corrector of the grade of a clip, or with
    /// `timeline` of the timeline grade (Ctrl+C on the Color page): its
    /// values, its keyframes, its label and whether it is on. Returns them
    /// as `settings`, ready for `grade.paste`. Without `node`, copy the
    /// whole clip grade of `clip`, with each node stack layer (Ctrl+C in
    /// the Thumbnail timeline). Returns it as `grade`, ready for
    /// `grade.apply`. The GUI also keeps them on its clipboard.
    #[serde(rename = "grade.copy")]
    GradeCopy {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The timeline grade of the open timeline, in place of clips.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
        node: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<CopiedNode>,
    },
    /// Make a corrector of a grade a shared node (Save as Shared Node), and
    /// lock it. A node with no label gets the label `Shared Node` and the
    /// number. Two shared nodes cannot have the same label. A change of a
    /// copy of a shared node goes to each copy: all its settings but its
    /// links, its place and its Magic Mask. Returns the `shared` number of
    /// the new shared node.
    #[serde(rename = "grade.share")]
    GradeShare {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
        node: u32,
    },
    /// Make a copy of a shared node in the grade of a clip, or in the
    /// timeline grade, a usual corrector (Convert to Corrector). It keeps
    /// its settings and its lock, and its label goes.
    #[serde(rename = "grade.unshare")]
    GradeUnshare {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        node: u32,
    },
    /// Add a copy of shared node `shared` to a grade, after `node`, as
    /// `grade.add` with `serial` does. Returns the `node` number of the copy.
    #[serde(rename = "grade.shared.add")]
    GradeSharedAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
        node: u32,
        shared: u64,
    },
    /// Delete shared node `shared` (Delete Shared Node). Each copy stays in
    /// its grade, with its links and its place, as a corrector with no
    /// adjustment and no label.
    #[serde(rename = "grade.shared.delete")]
    GradeSharedDelete { shared: u64 },
    /// Ripple Node Changes to Selected Clips: give the changes of a
    /// corrector of the grade of a clip to the corrector of the same number
    /// in the grades of other clips. A change is a setting that differs
    /// from `before`. A changed part that one of the two has at its usual
    /// value goes whole, and so do changed keyframes. A target with
    /// keyframes keeps them, and each of them takes the new values. The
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
        /// The clips that take the changes.
        clips: OneOrMany<ClipRef>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        /// How far the picture moves to the right, in widths of the frame,
        /// from -4 to 4.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// How far the picture moves up, in heights of the frame, from -4 to
        /// 4.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tilt: Option<f64>,
        /// From 0.25 to 4, about the middle of the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<f64>,
        /// Degrees clockwise about the middle of the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate: Option<f64>,
        /// From 0.25 to 4.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        /// From 0.25 to 4.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip_horizontal: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip_vertical: Option<bool>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector or the key mixer, from 1. Left out:
        /// each corrector and each key mixer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// With `node`: only the keyframes of this window of the node, in
        /// its own track. Left out: the keyframes of the node and of each of
        /// its windows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The Input Sizing keyframes of the clip, in the Sizing track, in
        /// place of the keyframes of the nodes. Not with `timeline`, `layer`,
        /// `node` or `window`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sizing: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// With `node`: only the keyframes of this window of the node, in
        /// its own track. Left out: the keyframes of the node and of each of
        /// its windows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The Input Sizing keyframes of the clip, in the Sizing track, in
        /// place of the keyframes of the nodes. Not with `timeline`, `layer`,
        /// `node` or `window`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sizing: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// With `node`: only the keyframes of this window of the node, in
        /// its own track. Left out: the keyframes of the node and of each of
        /// its windows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The Input Sizing keyframes of the clip, in the Sizing track, in
        /// place of the keyframes of the nodes. Not with `timeline`, `layer`,
        /// `node` or `window`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sizing: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// With `node`: only the keyframes of this window of the node, in
        /// its own track. Left out: the keyframes of the node and of each of
        /// its windows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The Input Sizing keyframes of the clip, in the Sizing track, in
        /// place of the keyframes of the nodes. Not with `timeline`, `layer`,
        /// `node` or `window`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sizing: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invert: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aspect: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tilt: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opacity: Option<f64>,
        /// One value for a circle, a curve or a gradient. Four for a linear
        /// window: left, top, right and bottom.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        soft: Option<Vec<f64>>,
        /// A polygon or a curve only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inside: Option<f64>,
        /// A polygon or a curve only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outside: Option<f64>,
        /// The corners of a polygon, 3 to 128. The four corners of a
        /// linear window: bottom left, top left, top right, bottom right.
        /// Three for each point of a curve: the in handle, the point and
        /// the out handle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<Vec<[f64; 2]>>,
        /// A curve only: the inner softness point of each point, as a move
        /// from that point. `inside` puts them back on an even edge, and so
        /// does a new number of `points` without `inner`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inner: Option<Vec<[f64; 2]>>,
        /// A curve only: the outer softness point of each point, as
        /// `inner`. `outside` puts them back on an even edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outer: Option<Vec<[f64; 2]>>,
        /// Auto-Keyframe of the window: on, a change on a frame where the
        /// window has no keyframe first adds a Dynamic keyframe there. Not
        /// with `frame_mode`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_key: Option<bool>,
        /// Follow a tracked motion path on this clip or another clip; null
        /// takes it off. Not on a gradient window, and not with `frame_mode`.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        follow: Option<Option<Box<PathFollowSet>>>,
    },
    /// Turn a circle, a linear window or a polygon of a corrector into a
    /// curve of the same shape, with no softness. The curve goes last in
    /// the window list, on. An added window goes away, and one of the
    /// first windows turns off. Returns the `window` number of the curve.
    #[serde(rename = "grade.window.convert")]
    GradeWindowConvert {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupGrade>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// Reset the Mask Settings: Quality `faster` and the usual Matte
        /// Finesse. All the tracked frames need a track again, also when no
        /// value changes. The other values of the request then apply.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
        /// Invert Mask: the mask is where the subjects are not.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invert: Option<bool>,
        /// Quality: `faster` gives a looser mask quickly, `better` more
        /// detail.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<crate::model::MaskQuality>,
        /// Matte Finesse Mode: `shrink`, `grow`, `opening` or `closing`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<crate::model::MorphMode>,
        /// Matte Finesse Shape: `square`, `circle` or `diamond`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shape: Option<crate::model::MorphShape>,
        /// Matte Finesse Radius, from 0 to 5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<u32>,
        /// Matte Finesse Iterations, from 1 to 30.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        iterations: Option<u32>,
        /// Matte Finesse Blur Radius, from 0 to 2000, in steps of 0.1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blur_radius: Option<f64>,
        /// Matte Finesse In/Out Ratio, from -100 to 100, in steps of 0.1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_out_ratio: Option<f64>,
        /// Matte Finesse Black Clip, from 0 to 100, in steps of 0.1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        black_clip: Option<f64>,
        /// Matte Finesse White Clip, from 0 to 100, in steps of 0.1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        white_clip: Option<f64>,
        /// The number of the click that changes, from 1, in the order of the
        /// clicks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click: Option<usize>,
        /// With `click`: the click on or off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        /// With `click`: the new place of the click, `[x, y]`, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// With `click`: a negative or a positive click.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        negative: Option<bool>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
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
        kind: crate::model::AlbumKind,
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
    /// the whole clip grade of each clip. `keyframes` places its keyframes.
    /// The project's `preserve_nodes` keeps the first nodes of each clip.
    /// With `pre_clip` or `post_clip`, layer 1 of the clip grade of the
    /// still replaces that grade of the color group of each clip, with no
    /// keyframes: each corrector keeps the values of the grabbed frame.
    /// With the `timeline` grade, the timeline grade of the still
    /// replaces the timeline grade of the open timeline. A timeline grade
    /// with keyframes is refused.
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
        /// How the keyframes of the clip grade go to each clip. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<crate::model::ApplyKeys>,
        /// With `current_frame`: the frame of the timeline that the grabbed
        /// frame goes on, in each clip. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Append Node Graph: add the nodes of a still after the output of
    /// grades. They take the picture that the grade gave out, and give the
    /// picture out. With the `clip` grade, the nodes of the same node stack
    /// layer of the clip grade of the still go to clips. With `pre_clip` or
    /// `post_clip`, the nodes of layer 1 go to that grade of the color
    /// group of each clip, with the values of the grabbed frame and no
    /// keyframes. With the `timeline` grade, the nodes of the
    /// timeline grade of the still go to the timeline grade of the open
    /// timeline. A still with no timeline grade changes nothing there. The
    /// keyframes of a clip grade keep their frames. A timeline grade with
    /// keyframes is refused.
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
        /// How the keyframes of the clip grade go to each clip. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<crate::model::ApplyKeys>,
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
    /// those of that shading element of a `text_plus`. With `pattern`, they
    /// are those of that pattern of a `tracker`, from 1. With a keyframe on
    /// `frame`, it removes the keyframes of those values on that frame.
    /// Without one, it puts a keyframe on `frame` on each of those values.
    /// With `ease`, it only gives the keyframes on `frame` that ease. A
    /// `frame` is a frame of the composition, as `comp.set` takes it.
    /// Without it, it is the frame at the playhead.
    #[serde(rename = "comp.key")]
    CompKey {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        element: Option<u8>,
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
    /// `export` and `status` of each.
    #[serde(rename = "render.list")]
    RenderList {},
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
        status: crate::model::RenderStatus,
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
        scope: crate::preferences::Scope,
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
        format: Option<crate::model::PluginFormat>,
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
        format: Option<crate::model::PluginFormat>,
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
        format: Option<crate::model::PluginFormat>,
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
    PreferencesSet(crate::preferences::PreferencesPatch),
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
        key: Option<crate::shortcuts::Combo>,
    },
    /// Give an action other keys in place of the ones it has (spec §11). A
    /// key belongs to one action: a key that another action has is refused,
    /// and the refusal names that action. A running GUI follows at once.
    #[serde(rename = "keys.set")]
    KeysSet {
        /// The action, as `keys.list` names it.
        action: crate::shortcuts::Action,
        /// Its keys, like `Ctrl+Shift+Z`, `F5` or `+`. Cmd and Option are
        /// other names for Ctrl and Alt. On macOS, Control and Meta are the
        /// Control key. With no keys, the action has no key.
        #[serde(default)]
        #[schemars(with = "Vec<String>")]
        keys: Vec<crate::shortcuts::Combo>,
    },
    /// Put the keys of the key set in force back (`keys.sets`). A key that
    /// another action has now is refused, and the refusal names that action.
    #[serde(rename = "keys.reset")]
    KeysReset {
        /// The action, as `keys.list` names it. Without it, every action.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<crate::shortcuts::Action>,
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
        keys: Option<crate::shortcuts::Custom>,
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
        tracks: Option<crate::model::AngleTracks>,
        /// How many angles the grid in the Source viewer shows at once. The
        /// grid then shows the page with the first angle that it showed
        /// before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        multicam_grid: Option<crate::model::MulticamGrid>,
        /// The page of angles in the Source viewer: its number from 1, or
        /// `next` or `previous`. The pages stop at the first and the last.
        /// When the playhead reaches another multicam clip, the page goes
        /// back to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        multicam_page: Option<crate::model::AngleChoice>,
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
        framing: Option<crate::preferences::Framing>,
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
        scale: Option<crate::preferences::ScopeScale>,
        /// Video Level Scopes: black at code 64 and white at code 940.
        /// `false` is Data Level Scopes, the default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video_levels: Option<bool>,
        /// What the Waveform shows: `y`, `cbcr` or `rgb`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_mode: Option<crate::preferences::WaveformMode>,
        /// In RGB mode, the Waveform shows red.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_red: Option<bool>,
        /// In RGB mode, the Waveform shows green.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_green: Option<bool>,
        /// In RGB mode, the Waveform shows blue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_blue: Option<bool>,
        /// What the Parade shows side by side: `rgb`, `yrgb` or `ycbcr`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_mode: Option<crate::preferences::ParadeMode>,
        /// The Vectorscope shows a line at the skin tone angle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skin_tone: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram: Option<bool>,
        /// The bands of the Histogram: `rgb` or `yrgb`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram_mode: Option<crate::preferences::HistogramMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity: Option<bool>,
        /// The graph of the CIE Chromaticity scope: `xy` or `uv`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_mode: Option<crate::preferences::ChromaticityMode>,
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
    /// `compound`, open a compound clip of the Media tab. With `clip`, open
    /// the file of a timeline clip. The timeline does not change.
    #[serde(rename = "viewer.load")]
    ViewerLoad {
        /// Media id (`m1`). Omitted when `generator`, `compound` or `clip` is set.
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
        /// Open the clip inside a compound clip (Match Frame to Source
        /// Clip). From Source Clip: the clip inside the compound clip at the
        /// source playhead, and the timeline playhead stays.
        #[serde(default)]
        inner: bool,
    },
    /// Play the viewer (`speed` < 0 plays backwards). With `viewer`, switch to it first.
    #[serde(rename = "player.play")]
    PlayerPlay {
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        viewer: Option<ViewerMode>,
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
        /// The track of the `equalizer`, `dynamics`, `pan`,
        /// `dialogue_leveler` or `insert` window. The `pan` window also
        /// takes a bus.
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
        album_sort: Option<crate::model::AlbumSort>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album_sort_order: Option<crate::model::SortOrder>,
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
        style: Option<crate::model::WipeStyle>,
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
        mode: Option<crate::model::SplitScreenMode>,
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
    /// control that the row of each audio track shows while the Automation
    /// button is on, and the Pencil. Answers what `gui.state` does.
    #[serde(rename = "gui.automation")]
    GuiAutomation {
        /// The control that the row of each audio track shows, as
        /// `{"A1": "fader"}`. `none` shows the clips only. A track left
        /// out keeps its control.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        tracks: BTreeMap<String, AutomationRow>,
        /// The Pencil: on, a drag on a row draws points. Left out, it
        /// keeps its state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pencil: Option<bool>,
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
    /// How many seconds the Audio Track mode of the Source Viewer shows
    /// around the playhead: 0.5, 1, 2, 5, 10, 30 or 60. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.audio_zoom")]
    GuiAudioZoom { seconds: f64 },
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

/// The values of a primary correction to change. Each value given replaces
/// its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeChange {
    /// Lift of red, green, blue and the master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<[f64; 4]>,
    /// Gamma of red, green, blue and the master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<[f64; 4]>,
    /// Gain of red, green, blue and the master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<[f64; 4]>,
    /// Offset of red, green and blue. 25 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    /// Contrast about the pivot, from 0 to 2. 1 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// The pivot of the contrast, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<f64>,
    /// Saturation, from 0 to 100. 50 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Hue, from 0 to 100. 50 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<f64>,
    /// How much the luma stays, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lum_mix: Option<f64>,
    /// Temp, from -4000 to 4000. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
    /// Tint, from -100 to 100. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
    /// Color Boost, from -100 to 100. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_boost: Option<f64>,
    /// Shadows, from -100 to 100. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<f64>,
    /// Highlights, from -100 to 100. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlights: Option<f64>,
    /// Midtone Detail, from -100 to 100. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtone_detail: Option<f64>,
    /// The Log Shadow wheel, red, green and blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_shadow: Option<[f64; 3]>,
    /// The Log Midtone wheel, red, green and blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_midtone: Option<[f64; 3]>,
    /// The Log Highlight wheel, red, green and blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_highlight: Option<[f64; 3]>,
    /// Where the Log Shadow range ends, above 0 and below the high range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_range: Option<f64>,
    /// Where the Log Highlight range starts, below 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_range: Option<f64>,
    /// The Custom curves of red, green, blue and luma. Each curve is a list
    /// of points `[input, output]`, from 0 to 1, with inputs that go up. A
    /// curve has 2 points at least: the black point and the white point.
    /// It has 1024 points at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curves: Option<crate::model::CustomCurves>,
    /// The Intensity of each Custom curve, red, green, blue and luma, from 0
    /// to 100. 100 for the whole curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_intensity: Option<[f64; 4]>,
    /// The Hue vs Hue curve: points `[hue, rotate]`, with hues from 0 to
    /// below 1 that go up (0 red, 1/6 yellow, 1/3 green, 1/2 cyan, 2/3 blue,
    /// 5/6 magenta) and rotates from -180 to 180 degrees. `[]` for no point.
    /// It has 1024 points at most, as each curve below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue_vs_hue: Option<Vec<[f64; 2]>>,
    /// The Hue vs Sat curve: points `[hue, saturation]`, with gains from 0
    /// to 2. `[]` for no point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue_vs_sat: Option<Vec<[f64; 2]>>,
    /// The Hue vs Lum curve: points `[hue, lum]`, with gains of the luma
    /// from 0 to 2. `[]` for no point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue_vs_lum: Option<Vec<[f64; 2]>>,
    /// The Lum vs Sat curve: points `[luma, saturation]`, with lumas from 0
    /// to 1 that go up, the first at 0 and the last at 1, and gains from 0
    /// to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lum_vs_sat: Option<Vec<[f64; 2]>>,
    /// The Sat vs Sat curve: points `[saturation, gain]`, with saturations
    /// from 0 to 1 that go up, the first at 0 and the last at 1, and gains
    /// from 0 to 2. A primary or a secondary color has the saturation 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_vs_sat: Option<Vec<[f64; 2]>>,
    /// The Sat vs Lum curve: points `[saturation, lum]`, as `sat_vs_sat`,
    /// with gains of the luma from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_vs_lum: Option<Vec<[f64; 2]>>,
    /// The Auto Color tool of the corrector changes the picture (true), or
    /// keeps its values and does nothing (false). The corrector needs the
    /// tool (`grade.auto_color` with `tool`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_color_on: Option<bool>,
}

/// What changes on a node of a grade, apart from the values of a corrector.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeNodeChange {
    /// Off, a corrector passes on the picture that comes into it, and a
    /// layer mixer mixes in `normal`. A parallel mixer mixes the same way
    /// off and on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Its place in the node editor, `[x, y]` in node widths across and
    /// node heights down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// The composite mode of a layer mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<BlendMode>,
    /// A mixer becomes this kind of mixer. A layer mixer starts at `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixer: Option<GradeMixer>,
    /// The label above it in the node editor. An empty text removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The gain of the key that a corrector or a key mixer gives out, from
    /// 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_gain: Option<f64>,
    /// The offset of the key that a corrector or a key mixer gives out,
    /// from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_offset: Option<f64>,
    /// The key that a corrector or a key mixer gives out is turned over: 1
    /// minus it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_invert: Option<bool>,
    /// The key that comes into a corrector is turned over: 1 minus it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_invert: Option<bool>,
    /// The key that comes into a corrector adds to the key of its windows.
    /// Off, it is Matte: the key is where both keys are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_mask: Option<bool>,
    /// The gain of the key that comes into a corrector, from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_gain: Option<f64>,
    /// The offset of the key that comes into a corrector, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_offset: Option<f64>,
    /// The blur of the key that comes into a corrector, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_blur: Option<f64>,
    /// The ratio of the blur of the key that comes into a corrector, from
    /// -1 to 1. Above 0 the blur is less high, and below 0 less wide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_input_blur_ratio: Option<f64>,
    /// The mode of the qualifier of a corrector: `hsl`, `rgb`, `lum` or
    /// `3d`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_mode: Option<crate::model::QualifierMode>,
    /// The Hue Center of the HSL qualifier of a corrector, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_hue_center: Option<f64>,
    /// The Hue Width of the HSL qualifier, from 0 to 100. A width below half
    /// the Hue Soft lowers the Hue Soft to 2 times the width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_hue_width: Option<f64>,
    /// The Hue Soft of the HSL qualifier, from 0 to 100. A soft above 2
    /// times the Hue Width raises the Hue Width to half the soft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_hue_soft: Option<f64>,
    /// The Hue Symmetry of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_hue_sym: Option<f64>,
    /// The Sat Low of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_sat_low: Option<f64>,
    /// The Sat High of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_sat_high: Option<f64>,
    /// The Sat Low Soft of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_sat_low_soft: Option<f64>,
    /// The Sat High Soft of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_sat_high_soft: Option<f64>,
    /// The Lum Low of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_lum_low: Option<f64>,
    /// The Lum High of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_lum_high: Option<f64>,
    /// The Lum Low Soft of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_lum_low_soft: Option<f64>,
    /// The Lum High Soft of the HSL qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_lum_high_soft: Option<f64>,
    /// The Red Low of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_red_low: Option<f64>,
    /// The Red High of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_red_high: Option<f64>,
    /// The Red Low Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_red_low_soft: Option<f64>,
    /// The Red High Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_red_high_soft: Option<f64>,
    /// The Green Low of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_green_low: Option<f64>,
    /// The Green High of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_green_high: Option<f64>,
    /// The Green Low Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_green_low_soft: Option<f64>,
    /// The Green High Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_green_high_soft: Option<f64>,
    /// The Blue Low of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_blue_low: Option<f64>,
    /// The Blue High of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_blue_high: Option<f64>,
    /// The Blue Low Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_blue_low_soft: Option<f64>,
    /// The Blue High Soft of the RGB qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_blue_high_soft: Option<f64>,
    /// The hue part of the HSL qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_hue: Option<bool>,
    /// The saturation part of the HSL qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_sat: Option<bool>,
    /// The luminance part of the HSL qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_lum: Option<bool>,
    /// The red part of the RGB qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_red: Option<bool>,
    /// The green part of the RGB qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_green: Option<bool>,
    /// The blue part of the RGB qualifier is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_blue: Option<bool>,
    /// The key of the qualifier is turned over: 1 minus it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_invert: Option<bool>,
    /// The gain of the key of the qualifier in the key of the corrector,
    /// from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_gain: Option<f64>,
    /// The offset of the key of the qualifier in the key of the corrector,
    /// from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_offset: Option<f64>,
    /// The key of the qualifier, after its gain and offset, is turned over:
    /// 1 minus it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_key_invert: Option<bool>,
    /// The key of the qualifier adds to the key of the windows. Off, it is
    /// Matte: the key is where both keys are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_mask: Option<bool>,
    /// The color space of the 3D qualifier: `yuv`, `hsl`, `hsp` or `lab`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_space_3d: Option<crate::model::Qualifier3dSpace>,
    /// The falloff mode of the 3D qualifier: `soft`, `flat`, `tight` or
    /// `luma`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_mode_3d: Option<crate::model::Qualifier3dMode>,
    /// The spill suppression of the 3D qualifier, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_despill: Option<f64>,
    /// The chroma tolerance of the 3D qualifier, from -160 to 160.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_chroma_tolerance: Option<f64>,
    /// The chroma softness of the 3D qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_chroma_softness: Option<f64>,
    /// Scale chroma softness of the 3D qualifier with stroke spread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_adaptive_softness: Option<bool>,
    /// Horizontal chroma shift of the 3D qualifier, from -2 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_chroma_x: Option<f64>,
    /// Vertical chroma shift of the 3D qualifier, from -2 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_chroma_y: Option<f64>,
    /// Chroma rotation of the 3D qualifier in degrees, from -360 to 360.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_chroma_angle: Option<f64>,
    /// Low luma offset of the 3D qualifier, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_luma_low_3d: Option<f64>,
    /// High luma offset of the 3D qualifier, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_luma_high_3d: Option<f64>,
    /// Low luma softness of the 3D qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_luma_low_soft_3d: Option<f64>,
    /// High luma softness of the 3D qualifier, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_luma_high_soft_3d: Option<f64>,
    /// Replace the stroke list of the 3D qualifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier_strokes: Option<Vec<crate::model::QualifierStroke>>,
    /// The input of a key mixer, from 0, that the `mix_` values change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u32>,
    /// The key of `input` is turned over: 1 minus it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_invert: Option<bool>,
    /// The key of `input` limits the mix to where it is. Off, it is Mask:
    /// the key adds to the mix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_matte: Option<bool>,
    /// The gain of the key of `input`, from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_gain: Option<f64>,
    /// The offset of the key of `input`, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_offset: Option<f64>,
    /// Locked, the node keeps its grade: the values, the keyframes and the
    /// Key Output of a corrector, and the kind and mode of a mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// Auto-Keyframe of a corrector or a key mixer. On, a change on a frame
    /// where the node has no keyframe first adds a Dynamic keyframe there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_key: Option<bool>,
    /// The pool item of the file of a matte node (Select Matte): the clip's
    /// own item, a clip matte of it, or a timeline matte. The label becomes
    /// the name of the item. `lum` turns on for a file with no alpha, and
    /// off for a file with alpha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<String>,
    /// The alpha output of a matte node gives the Rec. 709 luma of the
    /// colors (Use Lum for Alpha Output). Off, it gives the alpha of the
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lum: Option<bool>,
}

/// A palette of a corrector on the Color page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradePalette {
    /// The values of the corrector: Primaries and Log.
    #[default]
    Primaries,
    /// The windows of the corrector.
    Window,
    /// The Tracker of the windows of the corrector: the moves that a track
    /// finds, the track buttons, and Clip and Frame. It has no values to
    /// clear.
    Tracker,
    /// The Key Input, the Qualifier controls and the Key Output, or the
    /// values of a key mixer.
    Key,
    /// The qualifier of the corrector: its mode and its ranges.
    Qualifier,
    /// The Custom curves of the corrector and their Intensity, and the Hue
    /// and Sat curves.
    Curves,
    /// The Magic Mask of the corrector: its clicks, their tracks, Invert
    /// Mask and Quality.
    MagicMask,
    /// The Input Sizing of the clip.
    Sizing,
    /// The Camera Raw palette of a RAW clip.
    CameraRaw,
}

/// Sidecar file operation for a Blackmagic RAW clip (`raw.sidecar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SidecarAction {
    /// Write the clip's current resolved settings to `<clip>.sidecar`.
    Save,
    /// Reload settings from `<clip>.sidecar` into the clip's metadata defaults.
    Reload,
}

/// The Custom curve that the Curves palette shows, and its link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveEdit {
    /// The link is on: an edit gives the curves of luma, red, green and
    /// blue the same points.
    #[default]
    All,
    /// The link is off, and the luma curve changes alone.
    Luma,
    /// The link is off, and the red curve changes alone.
    Red,
    /// The link is off, and the green curve changes alone.
    Green,
    /// The link is off, and the blue curve changes alone.
    Blue,
}

/// The curve that the Curves palette shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveMode {
    /// The Custom curves and their Intensity.
    #[default]
    Custom,
    /// The Hue vs Hue curve.
    HueVsHue,
    /// The Hue vs Sat curve.
    HueVsSat,
    /// The Hue vs Lum curve.
    HueVsLum,
    /// The Lum vs Sat curve.
    LumVsSat,
    /// The Sat vs Sat curve.
    SatVsSat,
    /// The Sat vs Lum curve.
    SatVsLum,
}

impl CurveMode {
    pub fn hsl(self) -> Option<crate::model::HslCurve> {
        use crate::model::HslCurve;
        match self {
            CurveMode::Custom => None,
            CurveMode::HueVsHue => Some(HslCurve::HueVsHue),
            CurveMode::HueVsSat => Some(HslCurve::HueVsSat),
            CurveMode::HueVsLum => Some(HslCurve::HueVsLum),
            CurveMode::LumVsSat => Some(HslCurve::LumVsSat),
            CurveMode::SatVsSat => Some(HslCurve::SatVsSat),
            CurveMode::SatVsLum => Some(HslCurve::SatVsLum),
        }
    }
}

/// How the Primaries palette shows the values of a corrector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrimariesView {
    /// Lift, Gamma, Gain and Offset as color wheels.
    #[default]
    Wheels,
    /// Lift, Gamma, Gain and Offset as bars.
    Bars,
    /// Shadow, Midtone, Highlight and Offset as color wheels.
    Log,
}

/// A kind of mixer of a grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeMixer {
    /// It adds the changes of its inputs.
    ParallelMixer,
    /// Each input goes over the inputs before it.
    LayerMixer,
}

/// Where a new corrector of a grade goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeAdd {
    /// After `node`: it takes the picture of `node`, and the input that took
    /// that picture by the oldest link takes its picture. After a key mixer,
    /// it takes the key of the mixer as a gray picture, and the input that
    /// took that key by the oldest link takes its picture.
    Serial,
    /// Before `node`: it takes what came into `node`, and `node` takes its
    /// picture. For a mixer, that is the first input of the mixer.
    Before,
    /// Beside the corrector `node`: it takes what comes into `node`. When
    /// `node` goes only into a mixer, of either kind, the mixer gets a new
    /// last input for it. Else a new parallel mixer takes both, and what
    /// took the picture of `node` takes the picture of the mixer.
    Parallel,
    /// As `parallel`, with a new layer mixer.
    Layer,
    /// After the node whose picture goes out. Its picture then goes out.
    Append,
    /// A corrector that joins nothing, at `place`.
    Corrector,
    /// As `serial` after the corrector `node`. Its key input takes the key
    /// of `node`, turned over.
    Outside,
    /// A key mixer with two inputs that take nothing, at `place`.
    KeyMixer,
    /// As `serial` after `node`: a splitter, a corrector on each of its
    /// three outputs, and a combiner that joins the three correctors. The
    /// returned `node` is the corrector of blue.
    SplitterCombiner,
    /// A splitter whose input takes nothing, at `place`.
    Splitter,
    /// A combiner whose three inputs take nothing, at `place`.
    Combiner,
    /// A matte node of the pool item `matte`, as `grade.set` with `matte`
    /// makes it. With `node`, a corrector, it goes below and to the left
    /// of `node`, and its alpha output goes to the key input of `node`.
    /// Without `node`, it joins nothing and goes at `place`. Only a clip
    /// grade takes it.
    Matte,
}

/// The channels of a printer point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrinterColor {
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Green and blue.
    Cyan,
    /// Red and blue.
    Magenta,
    /// Red and green.
    Yellow,
    /// Red, green and blue.
    Master,
}

/// What Clear Track Automation gives the controls that had points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationClear {
    /// Their defaults: the fader at 0 dB, the pan at the middle, the mute
    /// off.
    Reset,
    /// Their values at the time `at` while the Automation button is on.
    /// While it is off, the values that they have.
    Hold,
}

/// The control that the row of an audio track shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRow {
    /// The clips only.
    None,
    /// The fader.
    Fader,
    /// The pan.
    Pan,
    /// The mute.
    Mute,
}

impl AutomationRow {
    pub fn param(self) -> Option<crate::automation::Param> {
        use crate::automation::Param;
        match self {
            AutomationRow::None => None,
            AutomationRow::Fader => Some(Param::Fader),
            AutomationRow::Pan => Some(Param::Pan),
            AutomationRow::Mute => Some(Param::Mute),
        }
    }
}

/// The text under each picture of the Thumbnail timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipLabel {
    /// The codec of the clip's video. A clip with no media shows its name.
    #[default]
    Codec,
    /// The name of the clip.
    Name,
    /// The version of its grade in use, with `(L)` for a local version.
    Version,
}

/// What to export and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExportParams {
    /// Output file; for `per_clip`, a directory. A timeline for other editors
    /// instead of media: `.otio` (the edit), `.otioz` (a zip bundle of the edit
    /// and its media) or `.otiod` (the same as a folder). `.tif` and `.exr`
    /// write one file for each frame: `out.tif` gives `out00000000.tif` and so on.
    pub output: PathBuf,
    /// Preset name (see `presets.list`). Default: from the output extension
    /// (`h264-master` settings for video, the matching `audio-*` preset for audio,
    /// `tiff` or `openexr` for frames).
    #[serde(default)]
    pub preset: Option<String>,
    /// Full settings instead of a preset.
    #[serde(default)]
    pub settings: Option<ExportSettings>,
    /// Overrides like `video.quality=20` or `audio.bitrate=192000`.
    /// `null` gives a field its default.
    #[serde(default)]
    pub set: Vec<String>,
    /// Timeline range. Default: In–Out if both marks are set, else everything.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// One file per clip (in the range) instead of one file.
    #[serde(default)]
    pub per_clip: bool,
    /// With `per_clip`, only these clips, by id. Each has a frame in the
    /// range. Left out: each clip in the range.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<String>,
    /// With `per_clip`, only the clips of the video tracks that meet this
    /// filter, as the Thumbnail timeline shows them. A job keeps the clips
    /// that meet it at `render.add`, as `clips`. Not with `clips`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_filter: Option<crate::model::ClipFilter>,
    /// Leave the video out.
    #[serde(default)]
    pub audio_only: bool,
    /// Shortcut for `video.encoder`.
    #[serde(default)]
    pub encoder: Option<EncoderChoice>,
    /// Per-clip file name: text with `{source}` (the name of the clip's
    /// source file), `{index}`, `{index:03}`, `{name}`, `{clip}` and
    /// `{media}`. Default: `{source}`. The frame count and `suffix` follow
    /// it.
    #[serde(default)]
    pub name: Option<String>,
    /// Name each per-clip file after its source file, with no `name`,
    /// frame count or `suffix`. Not with an image sequence.
    #[serde(default)]
    pub source_names: bool,
    /// Per-clip text after the name and its frame count. A `unique` suffix
    /// goes after it. Not with an image sequence.
    #[serde(default)]
    pub suffix: Option<String>,
    /// Leave the frame count out of the per-clip names. The count is the
    /// source timecode of the clip's first frame, in frames of the source,
    /// with `video.filename_digits` digits (8 when unset). A name that ends
    /// in a digit gets `_` before it. An image sequence numbers its frames
    /// from it. Not with an image sequence.
    #[serde(default)]
    pub no_frame_count: bool,
    /// Put the clip's track and its place on the track (`V1-0001`) before
    /// each per-clip name, or after its `suffix`. The frame count stays.
    /// Not with `source_names` or an image sequence.
    #[serde(default)]
    pub unique: Option<UniqueAs>,
    /// A folder for the per-clip files, in the folders that
    /// `source_levels` and `separate_folders` make.
    #[serde(default)]
    pub subfolder: Option<String>,
    /// Put each per-clip file in a folder of its own: `Event__`, the number
    /// of its track and its place on the track, 4 digits each
    /// (`Event__0001_0002`). It goes in the `source_levels` folders. Not
    /// with `commercial`.
    #[serde(default)]
    pub separate_folders: bool,
    /// Use commercial workflow: with `per_clip`, each clip renders each
    /// version of the kind that it uses, but the versions with Render
    /// Disabled. The first of them goes where `per_clip` puts it. The next
    /// go into the folders `Ev0000.Alt01.FIRST_LAST`, `Ev0000.Alt02.FIRST_LAST`
    /// and so on, after `subfolder`. FIRST and LAST are the first and the
    /// last source frame count of the clip, 8 digits each.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commercial: bool,
    /// Alternative pass offset, with `commercial`: the files of `Alt01` move
    /// their frame count and their start timecode by this length, the files
    /// of `Alt02` by two times this length, and so on. Left out: no offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_offset: Option<DurationSpec>,
    /// With `commercial`: put the files of each clip in a folder
    /// `FIRST_LAST`, in the `source_levels` folders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_folders: bool,
    /// With `commercial`: each folder of a version has the name of the
    /// version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub version_folders: bool,
    /// The number of folders of each clip's source path to make again in
    /// `output`. 0 makes none.
    #[serde(default)]
    pub source_levels: u32,
    /// How `source_levels` counts. Default: `tail`.
    #[serde(default)]
    pub levels_from: LevelsFrom,
    /// Replace existing output files.
    #[serde(default)]
    pub overwrite: bool,
    /// Return at once with a job id instead of waiting (running GUI only;
    /// see `jobs.*`).
    #[serde(default)]
    pub background: bool,
    /// The subtitle tracks (`S1`) that go out with the export, as
    /// `subtitles_as` says. Files beside media start at zero; beside a
    /// timeline file (`.otio`) they are in its timecode. Default: as files,
    /// none beside media and every track with cues beside a timeline file;
    /// as a stream or burned in, the shown track.
    #[serde(default)]
    pub subtitles: Option<Vec<String>>,
    /// How `subtitles` go out with media. Default: `file`.
    #[serde(default)]
    pub subtitles_as: Option<SubtitlesAs>,
    /// The subtitle files' format. Default: SRT.
    #[serde(default)]
    pub subtitle_format: Option<SubtitleFormat>,
    /// Download Voice Isolation's model and the AI upscalers' weights, each
    /// checked against its SHA-256, and let macOS download its
    /// super-resolution models, if the export needs them and this computer
    /// doesn't have them yet. Without them, the export is an error that says
    /// what would be downloaded.
    #[serde(default)]
    pub download: bool,
    /// More files that the same render writes, each in a format of its own.
    /// The first output is `output`. Not with `per_clip`,
    /// `video.bypass_reencode` or two passes of a CPU encoder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_outputs: Vec<crate::export::MoreOutput>,
}

/// How the speech to transcribe is found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FindSpeech {
    /// The built-in voice-activity model hears where people speak.
    Voice,
    /// All sound louder than a level: singing and speech over music too.
    #[default]
    Sound,
    /// All of the audio, the silences too.
    None,
}

/// A part of a clip that `clip.paste_attributes` and
/// `clip.remove_attributes` change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipAttribute {
    /// Its own Clip Color.
    ClipColor,
    /// The Composite Mode.
    CompositeMode,
    /// The Opacity and its keyframes.
    Opacity,
    /// The Position and its keyframes.
    Position,
    /// The Rotation Angle and its keyframes.
    Rotation,
    /// The Anchor Point and its keyframes.
    Anchor,
    /// The Pitch and its keyframes.
    Pitch,
    /// The Yaw and its keyframes.
    Yaw,
    /// The Zoom X and its keyframes.
    ZoomX,
    /// The Zoom Y and its keyframes.
    ZoomY,
    /// The Crop Left and its keyframes.
    CropLeft,
    /// The Crop Right and its keyframes.
    CropRight,
    /// The Crop Top and its keyframes.
    CropTop,
    /// The Crop Bottom and its keyframes.
    CropBottom,
    /// The Crop Softness and its keyframes.
    CropSoftness,
    /// The vertical flip.
    FlipVertical,
    /// The horizontal flip.
    FlipHorizontal,
    /// The Retime Process.
    RetimeProcess,
    /// The effects on the picture, with their keyframes.
    VideoEffects,
    /// The grade of the Color page, with its keyframes.
    Grade,
    /// The composition of the Effects page.
    Composition,
    /// The volume and its keyframes.
    Volume,
    /// The compressor, Noise Reduction and the Reverb.
    AudioEffects,
    /// The equalizer.
    Equalizer,
    /// The speed (Retime Effects). A speed with keyframes does not paste.
    Speed,
    /// Voice Isolation. Only `clip.remove_attributes` takes it.
    VoiceIsolation,
    /// The Dialogue Leveler. Only `clip.remove_attributes` takes it.
    DialogueLeveler,
}

/// Where `clip.paste_attributes` and `edit.change_speed` put the keyframes
/// in each clip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyTiming {
    /// The same frames from the start of the clip (Maintain Timing).
    #[default]
    Maintain,
    /// Stretch to Fit: in a paste, the same part of the length of the clip.
    /// In a speed change, the same source frames.
    Stretch,
}

/// Where `unique` puts the track and the place of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UniqueAs {
    /// `V1-0001_name`.
    Prefix,
    /// `name_V1-0001`.
    Suffix,
}

/// How `source_levels` counts the folders of a source path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelsFrom {
    /// The last folders: 1 keeps the folder that holds the file.
    #[default]
    Tail,
    /// The folders after the first levels of the path, with the drive as
    /// level 1: 1 keeps all the folders, 2 also drops the first folder.
    /// Only on a path with a drive letter.
    Head,
}

/// How subtitle tracks go out with an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitlesAs {
    /// A file beside the output for each track (`subtitle_format`).
    File,
    /// A subtitle stream in the output for each track: mov_text in MP4, MOV
    /// and M4A, SubRip in Matroska, WebVTT in WebM.
    Stream,
    /// One track drawn into the picture.
    Burn,
}

/// What kind of track `track.add` makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NewTrack {
    Video,
    Audio,
    Subtitle,
}

/// How a subtitle file's times count frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleTimeBase {
    /// `real`, unless the times with fractions of a second fall on timecode
    /// frames and clearly off the frames of real time; round times (whole
    /// seconds, tenths) count for neither. The answer says which, and why
    /// when it is `label`.
    Auto,
    /// Seconds of real time: frame n at n divided by the frame rate (23.976
    /// counts 01:00:00:00 as 01:00:03.600).
    Real,
    /// Timecode read as a clock: whole seconds and frames at the timecode's
    /// rate (01:00:00:00 is 01:00:00.000 at 23.976).
    Label,
}

/// A word from `analyze.words`, sent back to `edit.ripple_delete_words`.
/// The cut uses `start` and `end`; `text` is ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpokenWord {
    #[serde(default)]
    pub text: String,
    pub start: TimeSpec,
    pub end: TimeSpec,
}

/// A speech recognition model: a GGUF file transcribe.cpp runs, or a paid
/// service. `models.list` gives each one's size, languages, limits and
/// price.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SpeechModel {
    /// Parakeet Ultra by Moondream (CC BY 4.0), the default: European
    /// languages, times per word.
    #[default]
    #[serde(rename = "parakeet-ultra")]
    ParakeetUltra,
    /// Qwen3-ASR 1.7B (Apache-2.0). It gives no times until transcribe.cpp
    /// runs its aligner, so its text is spread over the speech in pieces of
    /// 10 s at the most, and its cues' times are estimates.
    #[serde(rename = "qwen3-asr")]
    Qwen3Asr,
    /// Whisper large-v3 (Apache-2.0): times per phrase.
    #[serde(rename = "whisper-large-v3")]
    WhisperLargeV3,
    /// xAI's `grok-voice-transcribe-2.0`, on xAI's servers: times per word.
    /// Everything heard goes in one request. It needs an xAI key and
    /// `send`.
    #[serde(rename = "xai")]
    Xai,
    /// Google's `gemini-3.5-transcribe`, on Google's servers: times per
    /// word, which vidcut always asks for. More speech than its limit is
    /// refused before anything is sent. It needs a Gemini key and `send`.
    #[serde(rename = "google")]
    Google,
}

impl SpeechModel {
    pub fn times_words(self) -> bool {
        crate::catalog::speech(self).times == Some(crate::transcript::Timing::Words)
    }

    pub fn paid(self) -> bool {
        matches!(self, Self::Xai | Self::Google)
    }

    pub fn dollars_per_hour(self) -> f64 {
        crate::catalog::speech(self)
            .price
            .map_or(0.0, |p| p.dollars_per_hour)
    }

    pub fn longest_secs(self) -> Option<f64> {
        crate::catalog::speech(self).value(crate::catalog::Measure::AudioSecs)
    }

    pub fn max_speakers(self) -> Option<u32> {
        crate::catalog::speech(self)
            .value(crate::catalog::Measure::Speakers)
            .map(|n| n as u32)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Parakeet Ultra",
            Self::Qwen3Asr => "Qwen3-ASR 1.7B",
            Self::WhisperLargeV3 => "Whisper large-v3",
            Self::Xai => "xAI Grok Transcribe",
            Self::Google => "Gemini 3.5 Transcribe",
        }
    }

    pub const fn company(self) -> &'static str {
        match self {
            Self::Xai => "xAI",
            Self::Google => "Google",
            _ => "",
        }
    }
}

/// The model on this computer that tells speakers apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerModel {
    /// MOSS-Transcribe-Diarize in English and Chinese, else Sortformer.
    #[default]
    Auto,
    /// MOSS-Transcribe-Diarize: English and Chinese, many speakers.
    Moss,
    /// NVIDIA's Sortformer: any language, fewer speakers (`models.list`).
    Sortformer,
}

impl SpeakerModel {
    pub fn max_speakers(self) -> Option<u32> {
        crate::catalog::speakers(self)
            .and_then(|m| m.value(crate::catalog::Measure::Speakers))
            .map(|n| n as u32)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Moss => "moss",
            Self::Sortformer => "sortformer",
        }
    }
}

/// A paid speech service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeechService {
    Xai,
    Google,
}

impl SpeechService {
    pub fn model(self) -> SpeechModel {
        match self {
            Self::Xai => SpeechModel::Xai,
            Self::Google => SpeechModel::Google,
        }
    }
}

/// xAI's speech-to-text options, by xAI's own names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct XaiOptions {
    /// Default: `grok-voice-transcribe-2.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Names and words to bias the transcript toward: 100 at most, 50
    /// characters each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyterm: Vec<String>,
    /// Numbers as digits ("$100" for "one hundred dollars"). It needs
    /// `language`, and works in Arabic, Chinese, English, French, German,
    /// Japanese, Portuguese, Russian, Spanish, Swedish and Vietnamese.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub format: bool,
    /// Keep filler words such as "uh" and "um". Default: true, so Delete
    /// Filler Words finds them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_words: Option<bool>,
    /// xAI's own voice gate, 0 to 1: quieter speech is skipped, and 0
    /// hears everything sent. Default: xAI's, 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_threshold: Option<f64>,
    /// Each channel on its own. The words are merged by time. With
    /// `speakers`, a word's speaker is its channel. A file with more
    /// channels than xAI allows (`models.list`) is refused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multichannel: bool,
}

/// Gemini's transcription options, by Google's own names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoogleOptions {
    /// Default: `gemini-3.5-transcribe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The languages spoken, as BCP-47 codes such as `fi-FI`, for speech
    /// that switches between them. Default: `language`, else Gemini tells.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub language_codes: Vec<String>,
}

/// Where speech is heard from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HearFrom {
    /// Each heard clip's file on its own, as Transcribe Audio hears it, its
    /// words kept with the file and placed through the clip.
    Media,
    /// The mix of the tracks heard.
    Mix,
    /// The words already kept for each heard clip's file, whichever model
    /// made them, placed through the clips; a file without any is
    /// transcribed first, as with `media`.
    Transcript,
}

/// A subtitle file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleFormat {
    /// SubRip (`.srt`).
    Srt,
    /// WebVTT (`.vtt`).
    Vtt,
    /// TTML, written as IMSC1 (`.ttml`).
    Ttml,
}

/// A part of a clip Ripple Delete Silence cuts: timeline frames
/// `start..end`, `end` excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipPart {
    pub clip: ClipRef,
    pub start: TimeSpec,
    pub end: TimeSpec,
}

/// The axes that `picture.reframe` moves the picture on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReframeMode {
    /// Each axis on which the picture is larger than the frame.
    #[default]
    Auto,
    /// Across only.
    Pan,
    /// Up and down only.
    Tilt,
}

impl ReframeMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Pan, Self::Tilt];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Pan => "Pan Only",
            Self::Tilt => "Tilt Only",
        }
    }
}

/// A box on the frame, as fractions of the frame from its top left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReframeBox {
    /// Its middle, `[x, y]`.
    pub center: [f64; 2],
    /// Its width and its height, each above 0 and at most 1.
    pub size: [f64; 2],
}

/// What Ripple Delete Silence counts as silence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detect {
    /// Sound below `threshold_db`.
    #[default]
    Level,
    /// Whatever the speech detector (Silero VAD, on the CPU) doesn't hear as
    /// speech: applause and room noise too.
    Speech,
}

/// One value of one effect of a clip. `effect` counts from 0, in the order
/// of the clip's effects (`picture.get`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct EffectParam {
    pub effect: usize,
    pub value: EffectValue,
}

/// The value that keyframes set (decisions D75 and D81).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum KeyParam {
    /// The volume of a clip's sound, in dB.
    #[default]
    Volume,
    /// The pan of a clip's sound, from -100 to 100. A value past an end is
    /// set to that end.
    Pan,
    /// Position X and Y: on a clip, as `position` of `picture.set`; on a
    /// title, as fractions of the frame. On a clip, X and Y each play
    /// keyframes of their own, and a keyframe here is a frame of either.
    /// On a title, one keyframe holds both.
    Position,
    /// Zoom X and Y. One number in `value` sets both. On a clip, X and Y
    /// each play keyframes of their own, and a keyframe here is a frame of
    /// either. On a title, one keyframe holds both.
    Zoom,
    /// Position X alone, on a clip or a subtitle. Its keyframes are apart
    /// from those of Y. `keyframes.list` shows a clip's position in this
    /// form.
    PositionX,
    /// Position Y alone, as `position_x`.
    PositionY,
    /// Zoom X alone, on a clip or a subtitle. Its keyframes are apart from
    /// those of Y. `keyframes.list` shows a clip's zoom in this form.
    ZoomX,
    /// Zoom Y alone, as `zoom_x`.
    ZoomY,
    /// Rotation in degrees.
    Rotation,
    /// The anchor point X and Y, one keyframe for both, as fractions of
    /// the picture.
    Anchor,
    /// Pitch, from -1.5 to 1.5.
    Pitch,
    /// Yaw, from -1.5 to 1.5.
    Yaw,
    /// Crop Left, as a fraction of the width.
    CropLeft,
    /// Crop Right, as a fraction of the width.
    CropRight,
    /// Crop Top, as a fraction of the height.
    CropTop,
    /// Crop Bottom, as a fraction of the height.
    CropBottom,
    /// Crop Softness, from -100 to 100.
    CropSoftness,
    /// Opacity, from 0 to 1.
    Opacity,
    /// The speed of a clip (decision D48). A speed keyframe cuts the speed
    /// section under it in two, at its speed. Its removal makes the two
    /// sections one, at the speed between the keyframes on each side, and
    /// the clip keeps its length. It takes no `value` or handles:
    /// `speed.set` sets the speed of a section. `keyframes.set` gives it
    /// `linear` or `ease_in_out`, as `speed.ease` does. It does not move or
    /// copy.
    /// `keyframes.add` skips a clip that cannot take one at `at`, and
    /// fails only when no clip can.
    Speed,
    /// The position of a title's text, x and y, one keyframe for both. On a
    /// lower third: both lines together, or the lower line when the lines
    /// are apart.
    TextPosition,
    /// The zoom of a title's text, x and y, one keyframe for both. On a
    /// lower third: as `text_position`.
    TextZoom,
    /// The rotation of a title's text in degrees. On a lower third: as
    /// `text_position`.
    TextRotation,
    /// The position of the upper line of a lower third. The lines go apart.
    UpperPosition,
    /// The zoom of the upper line of a lower third. The lines go apart.
    UpperZoom,
    /// The rotation of the upper line of a lower third. The lines go apart.
    UpperRotation,
    /// The position of the lower line of a lower third. The lines go apart.
    LowerPosition,
    /// The zoom of the lower line of a lower third. The lines go apart.
    LowerZoom,
    /// The rotation of the lower line of a lower third. The lines go apart.
    LowerRotation,
    /// The Center X of a Four Color Gradient, from -1 to 1. A number past an
    /// end takes that end.
    CenterX,
    /// The Center Y of a Four Color Gradient, from -1 to 1. A number past an
    /// end takes that end.
    CenterY,
    /// The offset of a title's shadow, x and y, one keyframe for both, as
    /// fractions of the picture, right and down, from -4 to 4. The title needs
    /// a `shadow`.
    ShadowOffset,
    /// The blur of a title's shadow, a whole number from 1 to 100. The title
    /// needs a `shadow`.
    ShadowBlur,
    /// The opacity of a title's shadow, from 0 to 1 in steps of 0.01. The
    /// title needs a `shadow`.
    ShadowOpacity,
    /// The outline width of a title's background, whole pixels of the
    /// timeline from 0 to 30. The title needs a `shape`.
    BackgroundOutlineWidth,
    /// The width of a title's background, as a fraction of the picture width,
    /// from 0 to 2. The title needs a `shape`.
    BackgroundWidth,
    /// The height of a title's background, as a fraction of the picture
    /// height, from 0 to 2. The title needs a `shape`.
    BackgroundHeight,
    /// The corner radius of a title's background, as a fraction of the
    /// picture height, from 0 to 1. The title needs a `shape`.
    BackgroundCornerRadius,
    /// The center of a title's background, x and y, one keyframe for both, as
    /// fractions of the picture from the title's position, right and down,
    /// from -4 to 4. The title needs a `shape`.
    BackgroundCenter,
    /// The opacity of a title's background, from 0 to 1 in steps of 0.01. The
    /// title needs a `background`.
    BackgroundOpacity,
    /// The text size of a title, as a fraction of the picture height, from
    /// 1/1080 to 4096/1080. On a lower third, it is the size of both lines.
    TextSize,
    /// The tracking of a title, from -4096 to 4096, as `tracking` in `style`.
    /// A scroll has none.
    TextTracking,
    /// The line spacing of a title, in pixels of the timeline from -4096 to
    /// 4096. A scroll has none.
    TextLineSpacing,
    /// The outline width of a title's text, in pixels of the timeline from 0
    /// to 16.
    TextOutlineSize,
    /// A value of an effect, as `{"effect": 0, "value": "strength"}`. Its
    /// numbers are those of `effects.set`. One number of a color has a value
    /// of its own, for example `color_red`. A `position` or a `center` is one
    /// value with x and y, one keyframe for both, as `[0.5, 0.5]`.
    /// `keyframes.list` names it in the same form.
    #[serde(untagged)]
    Effect(EffectParam),
}

impl KeyParam {
    pub const ALL: [KeyParam; 41] = [
        KeyParam::Volume,
        KeyParam::Pan,
        KeyParam::ZoomX,
        KeyParam::ZoomY,
        KeyParam::PositionX,
        KeyParam::PositionY,
        KeyParam::Rotation,
        KeyParam::Anchor,
        KeyParam::Pitch,
        KeyParam::Yaw,
        KeyParam::CropLeft,
        KeyParam::CropRight,
        KeyParam::CropTop,
        KeyParam::CropBottom,
        KeyParam::CropSoftness,
        KeyParam::Opacity,
        KeyParam::Speed,
        KeyParam::TextPosition,
        KeyParam::TextZoom,
        KeyParam::TextRotation,
        KeyParam::UpperPosition,
        KeyParam::UpperZoom,
        KeyParam::UpperRotation,
        KeyParam::LowerPosition,
        KeyParam::LowerZoom,
        KeyParam::LowerRotation,
        KeyParam::CenterX,
        KeyParam::CenterY,
        KeyParam::ShadowOffset,
        KeyParam::ShadowBlur,
        KeyParam::ShadowOpacity,
        KeyParam::BackgroundOutlineWidth,
        KeyParam::BackgroundWidth,
        KeyParam::BackgroundHeight,
        KeyParam::BackgroundCornerRadius,
        KeyParam::BackgroundCenter,
        KeyParam::BackgroundOpacity,
        KeyParam::TextSize,
        KeyParam::TextTracking,
        KeyParam::TextLineSpacing,
        KeyParam::TextOutlineSize,
    ];

    pub const STYLED: [(KeyParam, EffectValue); 13] = [
        (KeyParam::ShadowOffset, EffectValue::ShadowOffset),
        (KeyParam::ShadowBlur, EffectValue::ShadowBlur),
        (KeyParam::ShadowOpacity, EffectValue::ShadowOpacity),
        (
            KeyParam::BackgroundOutlineWidth,
            EffectValue::BackgroundOutlineWidth,
        ),
        (KeyParam::BackgroundWidth, EffectValue::BackgroundWidth),
        (KeyParam::BackgroundHeight, EffectValue::BackgroundHeight),
        (
            KeyParam::BackgroundCornerRadius,
            EffectValue::BackgroundCornerRadius,
        ),
        (KeyParam::BackgroundCenter, EffectValue::BackgroundCenter),
        (KeyParam::BackgroundOpacity, EffectValue::BackgroundOpacity),
        (KeyParam::TextSize, EffectValue::TextSize),
        (KeyParam::TextTracking, EffectValue::TextTracking),
        (KeyParam::TextLineSpacing, EffectValue::TextLineSpacing),
        (KeyParam::TextOutlineSize, EffectValue::TextOutlineSize),
    ];

    pub fn style_value(self) -> Option<EffectValue> {
        Self::STYLED
            .into_iter()
            .find_map(|(param, v)| (param == self).then_some(v))
    }

    pub fn of_style(v: EffectValue) -> Option<KeyParam> {
        Self::STYLED
            .into_iter()
            .find_map(|(param, value)| (value == v).then_some(param))
    }

    pub fn on_line(self) -> (KeyParam, Option<LowerThirdLine>) {
        match self {
            KeyParam::UpperPosition => (KeyParam::TextPosition, Some(LowerThirdLine::Upper)),
            KeyParam::UpperZoom => (KeyParam::TextZoom, Some(LowerThirdLine::Upper)),
            KeyParam::UpperRotation => (KeyParam::TextRotation, Some(LowerThirdLine::Upper)),
            KeyParam::LowerPosition => (KeyParam::TextPosition, Some(LowerThirdLine::Lower)),
            KeyParam::LowerZoom => (KeyParam::TextZoom, Some(LowerThirdLine::Lower)),
            KeyParam::LowerRotation => (KeyParam::TextRotation, Some(LowerThirdLine::Lower)),
            whole => (whole, None),
        }
    }

    pub fn for_line(self, line: LowerThirdLine) -> KeyParam {
        match (self, line) {
            (KeyParam::TextPosition, LowerThirdLine::Upper) => KeyParam::UpperPosition,
            (KeyParam::TextZoom, LowerThirdLine::Upper) => KeyParam::UpperZoom,
            (KeyParam::TextRotation, LowerThirdLine::Upper) => KeyParam::UpperRotation,
            (KeyParam::TextPosition, LowerThirdLine::Lower) => KeyParam::LowerPosition,
            (KeyParam::TextZoom, LowerThirdLine::Lower) => KeyParam::LowerZoom,
            (KeyParam::TextRotation, LowerThirdLine::Lower) => KeyParam::LowerRotation,
            (whole, _) => whole,
        }
    }

    pub fn of_text(v: crate::keyframes::PictureValue) -> Option<KeyParam> {
        match v {
            crate::keyframes::PictureValue::Position => Some(KeyParam::TextPosition),
            crate::keyframes::PictureValue::Zoom => Some(KeyParam::TextZoom),
            crate::keyframes::PictureValue::Rotation => Some(KeyParam::TextRotation),
            _ => None,
        }
    }

    pub fn on_text(self) -> bool {
        matches!(
            self.on_line().0,
            KeyParam::TextPosition | KeyParam::TextZoom | KeyParam::TextRotation
        )
    }
}

/// A step between keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepType {
    /// The earlier value holds up to the frame before the later keyframe.
    In,
    /// The later value starts on the frame after the earlier keyframe.
    Out,
    /// No step: the curve between the keyframes.
    None,
}

impl StepType {
    pub fn step(self) -> Option<crate::model::KeyStep> {
        match self {
            Self::In => Some(crate::model::KeyStep::In),
            Self::Out => Some(crate::model::KeyStep::Out),
            Self::None => None,
        }
    }
}

/// How picked keyframes repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoopType {
    /// No repeat.
    None,
    /// Each repeat starts again from the first keyframe. The frame of the
    /// last keyframe shows the value of the first.
    Loop,
    /// The curve plays forward to the last keyframe, then back to the
    /// first.
    PingPong,
    /// Each repeat starts again from the first keyframe, and it adds the
    /// last keyframe's value less the first keyframe's value.
    Relative,
}

impl LoopType {
    pub fn repeat(self) -> Option<crate::model::KeyRepeat> {
        match self {
            Self::None => None,
            Self::Loop => Some(crate::model::KeyRepeat::Loop),
            Self::PingPong => Some(crate::model::KeyRepeat::PingPong),
            Self::Relative => Some(crate::model::KeyRepeat::Relative),
        }
    }
}

/// A stretch of keyframes: `about` stays, and each distance from it
/// grows by the factor `by`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyScale {
    /// A timeline frame for `time`, a value for `value`.
    pub about: f64,
    /// More than 0.
    pub by: f64,
}

/// The keyframes of one value to copy or cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyPicks {
    pub param: KeyParam,
    /// The source frames of the keyframes. Without them, every keyframe of
    /// the value.
    #[serde(default)]
    pub frames: Option<OneOrMany<i64>>,
}

/// The settings of a corrector: what `grade.copy` returns and
/// `grade.paste` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedNode {
    /// Its values before its first keyframe.
    pub values: crate::model::Corrector,
    /// Its keyframes, each on its frame from the start of the clip. Left
    /// out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<crate::model::GradeKey>,
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub on: bool,
    /// As `animated` of a grade node. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    /// As `key` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyOutput::is_usual")]
    pub key: crate::model::KeyOutput,
    /// As `key_input` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyInput::is_usual")]
    pub key_input: crate::model::KeyInput,
    /// As `qualifier` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::Qualifier::is_usual")]
    pub qualifier: crate::model::Qualifier,
    /// As `windows` of a grade node. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<crate::model::GradeWindow>,
    /// The shared node that the node is a copy of. A paste makes the
    /// target node a copy of it too. Left out when the node is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<u64>,
}

/// A copied keyframe: what `keyframes.copy` returns and `keyframes.paste`
/// takes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedKey {
    pub param: KeyParam,
    /// The kind of the effect, on a keyframe of an effect value. A paste puts
    /// the keyframe only on an effect of this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<EffectType>,
    /// Timeline frames after the first copied keyframe.
    pub offset: i64,
    /// A number, or x and y for position, zoom, the anchor point and an
    /// effect's `position` or `center`.
    pub value: KeyValue,
    /// The ease. A paste sets its handles again for the new neighbors.
    /// Without it, the paste keeps the handles as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
    /// The In handle, when the keyframe has one.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// The Out handle, when the keyframe has one.
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
    /// On `text_position`: the handle toward the keyframe before it, a
    /// point in the picture. A paste on a title keeps it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_point: Option<[f64; 2]>,
    /// On `text_position`: the handle toward the keyframe after it, a
    /// point in the picture. A paste on a title keeps it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_point: Option<[f64; 2]>,
}

/// A keyframe value: one number, or x and y for position, zoom, the anchor
/// point and an effect's `position` or `center`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum KeyValue {
    /// One number.
    Scalar(f64),
    /// X then Y.
    Pair([f64; 2]),
}

impl KeyValue {
    pub fn pair(self) -> [f64; 2] {
        match self {
            KeyValue::Scalar(n) => [n, n],
            KeyValue::Pair(v) => v,
        }
    }

    pub fn scalar(self) -> Option<f64> {
        match self {
            KeyValue::Scalar(n) => Some(n),
            KeyValue::Pair(_) => None,
        }
    }
}

/// What `clip.normalize` measures and the levels it aims at (decision D80).
/// The loudness modes all measure integrated loudness (ITU-R BS.1770, with
/// its gates), in LUFS; they differ in their target and their peak limit.
/// "fixed" values can't be changed; the others are defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NormalizeMode {
    /// The highest sample, in dBFS. Target -9.
    SamplePeak,
    /// The highest true peak, between the samples too, in dBTP. Target -2.
    TruePeak,
    /// Loudness, target -23 LUFS, no peak limit.
    #[serde(rename = "bs1770_1")]
    Bs1770v1,
    /// Loudness, target -23 LUFS, peak limit -2 dBTP.
    #[serde(rename = "bs1770_4")]
    Bs1770v4,
    /// ATSC A/85: -24 LUFS and -2 dBTP, fixed.
    AtscA85,
    /// EBU R128: -23 LUFS fixed, peak limit -1 dBTP.
    EbuR128,
    /// OP-59: -24 LUFS and -2 dBTP, fixed.
    Op59,
    /// TR-B32: -24 LUFS and -1 dBTP, fixed.
    TrB32,
    /// AGCOM 219/09/CSP: -24 LUFS and -2 dBTP, fixed.
    Agcom,
    /// Netflix: -27 LUFS and -2 dBTP, fixed.
    Netflix,
    /// YouTube: -14 LUFS and -1 dBTP, fixed.
    #[default]
    Youtube,
    /// Disney, stereo: -24 LUFS fixed, no peak limit.
    DisneyStereo,
    /// Disney, 5.1 and up: -27 LUFS and -2 dBTP, fixed.
    DisneySurround,
    /// Tencent Video: target -16 LUFS, peak limit -2 dBTP.
    TencentVideo,
}

/// Where `timeline.import` puts the timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// A new timeline, named after the file, which opens. A name that
    /// another timeline has is refused.
    #[default]
    New,
    /// Its tracks after the last clip of the open timeline.
    Append,
    /// Its tracks instead of the timeline's clips, markers and marks. A file
    /// with tracks and no clips leaves an empty timeline.
    Replace,
    /// One compound clip after the last clip, holding its tracks.
    Compound,
    /// Only its media, into the pool.
    Media,
}

/// How the viewer's timecode field counts (decision D91).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimecodeDisplay {
    #[default]
    Auto,
    SourceTimecode,
    SourceFrame,
    RecordTimecode,
    RecordFrame,
    Timer1,
    Timer2,
}

/// What the single viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewerMode {
    #[serde(alias = "source", alias = "clip")]
    SourceClip,
    #[serde(alias = "tape")]
    SourceTape,
    #[serde(alias = "multi")]
    MultiSource,
    Timeline,
}

impl ViewerMode {
    pub fn is_source(self) -> bool {
        self != Self::Timeline
    }
}

/// How much of the window the viewer fills.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewerFrame {
    #[default]
    Page,
    Enhanced,
    FullScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerFrameKey {
    FullScreen,
    Enhanced,
    Escape,
}

pub fn viewer_frame_after(frame: ViewerFrame, key: ViewerFrameKey) -> ViewerFrame {
    match key {
        ViewerFrameKey::Escape => ViewerFrame::Page,
        ViewerFrameKey::FullScreen => match frame {
            ViewerFrame::FullScreen => ViewerFrame::Page,
            ViewerFrame::Page | ViewerFrame::Enhanced => ViewerFrame::FullScreen,
        },
        ViewerFrameKey::Enhanced => match frame {
            ViewerFrame::Enhanced => ViewerFrame::Page,
            ViewerFrame::Page | ViewerFrame::FullScreen => ViewerFrame::Enhanced,
        },
    }
}

/// How `edit.resync` brings clips back into sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resync {
    /// Slip into Place: slip the content of the clip, and keep its place.
    Slip,
    /// Move into Place: move the clip, over what is there.
    Move,
    /// Slip Others into Place: slip the content of each other clip of its
    /// group that is out of sync with it, each by its own offset.
    SlipOthers,
    /// Move Others into Place: move each other clip of its group that is
    /// out of sync with it, each by its own offset, over what is there.
    MoveOthers,
    /// Resync Clip: move the clip until its source timecode is the
    /// timeline timecode, with its linked clips, over what is there. The
    /// source start and the length stay. A clip with a speed change, or
    /// with no source timecode, does not take it.
    Timecode,
}

/// What a trim of an edit moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrimSide {
    /// The outgoing clip's Out.
    Out,
    /// The incoming clip's In.
    In,
    /// Both: a roll.
    #[default]
    Both,
    /// Its audio edit: the edge of a linked sound clip on an audio track,
    /// the J/L handle (decision D20).
    Audio,
}

/// What `gui.timeline` changes (omitted: stays as it is).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineOptions {
    /// The lower timeline's zoom: pixels a frame, 0.01 to 40.
    #[serde(default)]
    pub zoom: Option<f64>,
    /// The lower timeline's playhead stays in the middle (decision D1).
    #[serde(default)]
    pub fixed_playhead: Option<bool>,
    /// Snap (N).
    #[serde(default)]
    pub snap: Option<bool>,
    /// Trim to Audio: during a drag that trims, rolls or slips, the clips
    /// that change show only their sound, as a waveform the full height of
    /// the track.
    #[serde(default)]
    pub trim_to_audio: Option<bool>,
    /// Linked Selection: a click selects a clip and the clips linked to it,
    /// and an edit acts on them all. Off, the linked parts show apart, and
    /// each acts alone. The Cut page acts as if it is on; `gui.state` gives
    /// the stored value.
    #[serde(default)]
    pub linked_selection: Option<bool>,
    /// Trim with Safe Edit: a trim stops at the neighboring clip.
    #[serde(default)]
    pub safe_edit: Option<bool>,
    /// Display Clip Names.
    #[serde(default)]
    pub names: Option<bool>,
    /// Display Clip Durations.
    #[serde(default)]
    pub durations: Option<bool>,
    /// Display Clip Status.
    #[serde(default)]
    pub status: Option<bool>,
    /// How a video clip shows its pictures.
    #[serde(default)]
    pub clip_view: Option<ClipView>,
    /// Display Audio Waveforms. Off, the audio tracks of the Edit page are
    /// at their least height.
    #[serde(default)]
    pub waveforms: Option<bool>,
    /// Display Subtitle Tracks: the Edit page shows the subtitle tracks.
    #[serde(default)]
    pub subtitle_tracks: Option<bool>,
    /// The height of each video track of the open timeline on the Edit
    /// page, 22 to 300 points. It also sets the tracks with a height of
    /// their own. Each timeline keeps its own heights.
    #[serde(default)]
    pub video_height: Option<f32>,
    /// The height of each audio track of the open timeline on the Edit
    /// page, 22 to 300 points. It also sets the tracks with a height of
    /// their own.
    #[serde(default)]
    pub audio_height: Option<f32>,
    /// Heights of single tracks of the open timeline on the Edit page, 22
    /// to 300 points, by track id.
    #[serde(default)]
    pub track_heights: BTreeMap<String, f32>,
    /// Where the fixed playhead of the Edit page stands: 0.1 (left) to 0.9
    /// (right) of the width of the tracks.
    #[serde(default)]
    pub fixed_at: Option<f32>,
    /// Display Non-Rectified Waveforms: each waveform is centered and
    /// mirrored. Off, it rises from the bottom of the clip.
    #[serde(default)]
    pub non_rectified: Option<bool>,
    /// Display Full Waveforms: the waveform of a clip on an audio track
    /// fills the clip. Off, the name of the clip has a band of its own.
    #[serde(default)]
    pub full_waveforms: Option<bool>,
    /// Display Waveform Borders: a dark edge around each waveform.
    #[serde(default)]
    pub waveform_borders: Option<bool>,
    /// The zoom of the waveforms, 0.25 to 8. 1 shows full scale at the
    /// edge of the clip.
    #[serde(default)]
    pub waveform_zoom: Option<f32>,
    /// The Boring Detector (decision D31).
    #[serde(default)]
    pub boring: Option<bool>,
    /// Its Boring Clips: clips longer than this many seconds, 1 to 300.
    #[serde(default)]
    pub boring_secs: Option<f64>,
    /// Its Jump Cuts: clips shorter than this many frames, 1 to 120.
    #[serde(default)]
    pub jump_frames: Option<i64>,
    /// Minimize Subtitle Track: the subtitle tracks drawn shorter.
    #[serde(default)]
    pub minimize_subtitles: Option<bool>,
    /// Exclusive Solo: a click on the Solo of a track takes the solo off
    /// each other track that is not Solo Safe.
    #[serde(default)]
    pub exclusive_solo: Option<bool>,
    /// Enable Multiview Edit Preview: on the Edit page, the Timeline Viewer
    /// shows two frames during a ripple or a roll, and four during a slip
    /// or a slide. Shift held during the drag shows the frame at the
    /// playhead.
    #[serde(default)]
    pub multiview: Option<bool>,
    /// Show Audio Track Layers: on the Edit and Audio pages, each audio
    /// track shows its layers, one row each, under an empty row that takes
    /// drops. Off, the clips on top show as one row. Shown, the edits layer
    /// as with `layered`, and a drop into the empty row layers on both pages.
    #[serde(default)]
    pub layers: Option<bool>,
    /// Layered Audio Editing: a drop on an audio track of the Audio page
    /// and a paste there put each clip on a layer above the clips that it
    /// covers. On the Edit and Audio pages, a trim over the next clip and a
    /// drag onto a clip also layer.
    #[serde(default)]
    pub layered: Option<bool>,
    /// Show Preview Marks: on the Edit page, three marked points show the
    /// fourth point that they imply, on the Timeline Ruler or in the jog
    /// bar of the Source Viewer.
    #[serde(default)]
    pub preview_marks: Option<bool>,
    /// The current flag color, which Mark > Add Flag > Current Selected adds.
    #[serde(default)]
    pub flag_color: Option<String>,
    /// The flag colors that the Edit page timeline hides (View > Show
    /// Flags). An empty list shows all.
    #[serde(default)]
    pub hidden_flags: Option<Vec<String>>,
}

/// How a video clip of the timeline shows its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipView {
    /// A row of its frames along its length.
    #[default]
    Filmstrip,
    /// Its color, with its first frame at its start and its last frame at
    /// its end. A short clip shows only its first frame.
    Thumbnail,
    /// Only its color.
    None,
}

/// What Dynamic Trim does with selected clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DynamicTrimMode {
    /// The clip stays and shows other frames of its media.
    Slip,
    /// The clip keeps its media and moves between its neighbors.
    Slide,
}

/// A clip edge that trims with `edit.trim`, in its `with`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrimEdge {
    pub clip: ClipRef,
    pub edge: Edge,
}

/// The tool of the Edit page's timeline. A drag of the middle of an edit
/// rolls it with each tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditTool {
    /// A drag of a clip's edge trims it with no ripple. A drag of a clip
    /// moves it.
    #[default]
    Selection,
    /// A trim of a clip's edge ripples each unlocked track. A drag of a
    /// clip's upper half slips it, and of its lower half slides it.
    Trim,
    /// A click on a clip cuts it at the frame under the pointer. With Snap
    /// on, the cut snaps to the playhead. With Linked Selection on, the
    /// clips linked to it are cut too.
    Blade,
}

/// A page of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    /// The timeline, the viewer and the Media tab.
    #[default]
    Cut,
    /// The Media tab, a Source Viewer and a Timeline Viewer, the
    /// Inspector, and one tall timeline with full track headers and the
    /// keyframe tray.
    Edit,
    /// The node editor of a clip's composition, its viewer and its
    /// Inspector.
    Effects,
    /// The primary correction of the clip at the playhead or of the
    /// timeline, its viewer and the timeline.
    Color,
    /// The render settings, the viewer and the timeline with the range to
    /// render, and the render queue.
    Export,
    /// The audio tracks as tall rows, with a header for each track, the
    /// meters and the viewer at the top, and the Mixer at the right.
    Audio,
}

/// A zoom of a node editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeZoom {
    /// One step larger.
    In,
    /// One step smaller.
    Out,
    /// All the nodes in view, as large as they fit.
    Fit,
    /// The usual size.
    Original,
}

/// The viewers that the effects page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Viewers {
    /// The two viewers, side by side.
    #[default]
    Both,
    /// Only the left viewer.
    Left,
    /// Only the right viewer.
    Right,
}

/// Which grade the Color page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeLevel {
    /// The grade of the topmost clip at the playhead that takes one.
    #[default]
    Clip,
    /// The Pre-Clip grade of the color group of that clip.
    PreClip,
    /// The Post-Clip grade of the color group of that clip.
    PostClip,
    /// The timeline grade, on the picture of all tracks.
    Timeline,
}

impl GradeLevel {
    pub fn group(self) -> Option<GroupGrade> {
        match self {
            Self::PreClip => Some(GroupGrade::Pre),
            Self::PostClip => Some(GroupGrade::Post),
            Self::Clip | Self::Timeline => None,
        }
    }
}

/// A grade of a color group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupGrade {
    /// The Pre-Clip grade: before the clip grade.
    Pre,
    /// The Post-Clip grade: after the clip grade.
    Post,
}

impl GroupGrade {
    pub fn level(self) -> GradeLevel {
        match self {
            Self::Pre => GradeLevel::PreClip,
            Self::Post => GradeLevel::PostClip,
        }
    }
}

/// A window `gui.show` opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GuiPanel {
    /// Quick Export.
    #[serde(alias = "quick-export")]
    QuickExport,
    /// Export jobs with their progress.
    Jobs,
    /// The Mixer: track faders, mute, solo and meters.
    Mixer,
    /// The Bus Format window: the buses of the open timeline. Each change
    /// in it applies at once.
    BusFormat,
    /// Application preferences.
    Preferences,
    /// Keyboard Customization: the keys of each action.
    KeyboardCustomization,
    /// The keyboard shortcuts.
    Help,
    /// The undo history.
    History,
    /// The Transcription window: the words of the source clip or the
    /// timeline, from their media's transcripts.
    Transcription,
    /// Known Voices: saved voice signatures recognized across projects.
    Voices,
    /// The metadata strip at the top of the Media tab: the selected
    /// media's format at a glance.
    Metadata,
    /// Clip Info: all that is known of the media selected in the pool, its
    /// file read again (`media.details`).
    ClipInfo,
    /// Manage Render Cache: the render cache of each project that vidcut
    /// opened on this computer (`cache.list`), to clear (`cache.clear`).
    ManageRenderCache,
    /// The Media tab. `gui.close` hides the pool, and the viewer takes
    /// its room.
    Media,
    /// The Sync Bin tab, in the Media tab's place: a row for each camera of
    /// the bin, and a grid of the cameras in the viewer.
    SyncBin,
    /// The Sync Clips window: lines up the files of the current bin by hand
    /// or by Auto Sync, and saves them as a synced group.
    SyncClips,
    /// The Transitions tab, in the Media tab's place: the transitions to
    /// drag onto an edit.
    Transitions,
    /// The Titles tab, in the Media tab's place: the kinds of title to
    /// drag onto the timeline.
    Titles,
    /// The Effects tab, in the Media tab's place: the effects to drag
    /// onto a clip.
    Effects,
    /// The Generators page of the Effects tab: the generators to drag onto
    /// the timeline.
    Generators,
    /// The Inspector tab, in the Media tab's place: the transform, crop
    /// and Dynamic Zoom of the selected clips, as numbers to type or drag.
    Inspector,
    /// The Keyframes tab: the keyed values of the first selected clip. On
    /// the Edit page it is a panel of its own at the left of the viewers.
    /// On the other pages it takes the Media tab's place.
    Keyframes,
    /// The keyframe tray under the timeline's tracks: the keyed values of
    /// the first selected clip, on the timeline's time.
    KeyframeTray,
    /// The Keyframes tab in a window of its own, on the Edit page. Closing
    /// it puts the tab back in its panel.
    KeyframeWindow,
    /// The viewer's Transform handles on the selected clip: move, zoom,
    /// stretch and turn its picture.
    Transform,
    /// The viewer's Crop handles on the selected clip, one on each side.
    Crop,
    /// The viewer's Dynamic Zoom boxes on the selected clip: the start box
    /// and the end box.
    DynamicZoom,
    /// The viewer's Speed tool on the selected clip: Add Speed Point, the
    /// speed keyframe buttons, Speed as a multiplier, Duration and Reset.
    SpeedTool,
    /// The viewer's Color tool on the selected clip: the switch, Auto Color
    /// and Reset of the Auto Color tool of node 1.
    ColorTool,
    /// The viewer's Smart Reframe box: the box on the frame that Reframe
    /// sends as the `reference` of `picture.reframe`.
    SmartReframe,
    /// The viewer's effect handle: a handle on the point of the effect that
    /// the Inspector picked, when it is on and has one. The clip is the one
    /// selected clip, or the topmost clip at the playhead when none is
    /// selected. A drag on the handle sends `effects.set` with that point.
    EffectsOverlay,
    /// The viewer's Tools row: Transform, Crop, Dynamic Zoom, Color, Effects
    /// Overlay and Smart Reframe, the flips, Swap, the ease, Auto Color and
    /// Reset.
    Tools,
    /// The text of a title, to edit in place in the viewer, with a caret at
    /// its end: the first selected title at the playhead, else the topmost
    /// title there. The Title section of the Inspector opens with it.
    /// Typing changes the title as `titles.set` with `text` does, and
    /// `gui.close` puts the change in.
    TitleText,
    /// The text of a `text_plus` node, to edit in place in the viewer of the
    /// effects page, with a caret at its end: the `text_plus` node that the
    /// viewer shows the controls of last. Typing changes the node as
    /// `comp.set` with `text` does, and `gui.close` puts the change in.
    TextPlusText,
    /// The Select Tool window of the effects page: it finds a tool by its
    /// name or its kind, and adds it as a click in the Effects Library does.
    SelectTool,
    /// The Effects Search window: it finds an effect by its name or its group,
    /// and adds it to the first selected clip with a picture.
    EffectsSearch,
    /// The Equalizer window of a track with sound: the switch, the Type,
    /// the curve and the bands of its equalizer.
    Equalizer,
    /// The Dynamics window of a track with sound: the switch, the Make Up
    /// gain and the Expander or Gate, Compressor and Limiter modules.
    Dynamics,
    /// The Pan window of a track with sound: the switch and Left/Right of
    /// its pan. That of a bus that outputs to another bus has Left/Right
    /// only.
    Pan,
    /// The Dialogue Leveler window of a track with sound: the switch,
    /// Mode, the three processes and Output Gain.
    DialogueLeveler,
    /// The window of an insert of a track with sound: the controls of its
    /// effect.
    Insert,
    /// The window of an audio plugin on a clip: its switch, reset,
    /// parameters and native plugin window button.
    Plugin,
    /// The meter panel at the top of the Audio page: a meter for each audio
    /// track and for the mix, and the viewer.
    Meters,
    /// The Source Viewer of the Edit page, beside the Timeline Viewer.
    /// `gui.close` gives Single Viewer Mode: one viewer, which shows the
    /// source or the timeline, as Q or `viewer.set` picks.
    SourceViewer,
    /// The Effects Library of the Edit page, in the place of the Media
    /// Pool: a bin list, and the transitions, titles, generators and
    /// effects of the chosen bin. On the Edit page, `transitions`, `titles`,
    /// `generators` and `effects` open it at their bin.
    EffectsLibrary,
    /// The Edit Index of the Edit page, in the place of the Media Pool: a
    /// row for each clip and transition of the timeline, as
    /// `timeline.index` gives them.
    EditIndex,
    /// The Tracks tab of the Index of the Edit page: a row for each track,
    /// with its name and its switches.
    TrackIndex,
    /// The Markers tab of the Index of the Edit page: a row for each marker
    /// of the timeline.
    MarkerIndex,
    /// The Audio Track mode of the Source Viewer of the Edit page: the
    /// waveform of each sound channel of the open clip, under a line of the
    /// whole clip. `gui.close` shows the picture again.
    AudioTrack,
}

/// The rows that the Edit Index shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IndexFilter {
    /// Each clip and each transition.
    #[default]
    All,
    /// The clips and the transitions of the video tracks.
    Video,
    /// The clips and the transitions of the audio tracks.
    Audio,
    /// The clips whose media has a flag of this color. Left out: a flag of
    /// any color.
    Flags {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with a marker of this color in the part of their media
    /// that they show. Left out: a marker of any color.
    Markers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with this clip color. Left out: any clip color.
    ClipColors {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The two clips of each through edit: a cut that `edit.join` removes.
    ThroughEdits,
    /// The clips whose media is offline.
    Offline,
    /// The clips with a speed other than 100%, a speed ramp or a freeze
    /// frame.
    Speed,
    /// The clips with a composite mode other than Normal, or an opacity
    /// other than 100.
    Composite,
    /// The clips with a changed transform.
    Transform,
    /// The clips with effects on their picture.
    Filters,
    /// The stills, and the clips with a freeze frame.
    Stills,
    /// The compound clips.
    Compounds,
}

/// A column of the Edit Index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexColumn {
    /// `#`: the number of the event.
    Number,
    /// `V`: the track.
    Track,
    /// `C`: C for a clip, D for a transition.
    Kind,
    /// `Dur`: the frames of a transition.
    Frames,
    SourceIn,
    SourceOut,
    RecordDuration,
    RecordIn,
    RecordOut,
    Name,
    /// The first frame of the media of the clip.
    SourceStart,
    /// The end of the media of the clip.
    SourceEnd,
    /// The length of the media of the clip.
    SourceDuration,
    Codec,
    SourceFps,
    Resolution,
    /// The colors of the flags of the clip, then those of the markers in it.
    Color,
    /// The notes of the markers in the clip: those of its media, then
    /// those of the timeline.
    Notes,
    /// The keywords of the markers in the clip.
    MarkerKeywords,
}

impl IndexColumn {
    pub const ALL: [IndexColumn; 19] = [
        IndexColumn::Number,
        IndexColumn::Track,
        IndexColumn::Kind,
        IndexColumn::Frames,
        IndexColumn::SourceIn,
        IndexColumn::SourceOut,
        IndexColumn::RecordDuration,
        IndexColumn::RecordIn,
        IndexColumn::RecordOut,
        IndexColumn::Name,
        IndexColumn::SourceStart,
        IndexColumn::SourceEnd,
        IndexColumn::SourceDuration,
        IndexColumn::Codec,
        IndexColumn::SourceFps,
        IndexColumn::Resolution,
        IndexColumn::Color,
        IndexColumn::Notes,
        IndexColumn::MarkerKeywords,
    ];

    pub fn title(self) -> &'static str {
        match self {
            IndexColumn::Number => "#",
            IndexColumn::Track => "V",
            IndexColumn::Kind => "C",
            IndexColumn::Frames => "Dur",
            IndexColumn::SourceIn => "Source In",
            IndexColumn::SourceOut => "Source Out",
            IndexColumn::RecordDuration => "Record Duration",
            IndexColumn::RecordIn => "Record In",
            IndexColumn::RecordOut => "Record Out",
            IndexColumn::Name => "Name",
            IndexColumn::SourceStart => "Source Start",
            IndexColumn::SourceEnd => "Source End",
            IndexColumn::SourceDuration => "Source Duration",
            IndexColumn::Codec => "Codec",
            IndexColumn::SourceFps => "Source FPS",
            IndexColumn::Resolution => "Resolution",
            IndexColumn::Color => "Color",
            IndexColumn::Notes => "Notes",
            IndexColumn::MarkerKeywords => "Marker Keywords",
        }
    }
}

/// Media tab sort orders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolSort {
    /// Import order.
    #[default]
    Added,
    Name,
    Duration,
    /// The file's modification time.
    Date,
    /// The label of the file's start timecode; media without one count
    /// as 00:00:00:00 (decision D59).
    Timecode,
    /// The camera name, then the start timecode. Media without a name come
    /// first.
    Camera,
    /// The day of Date Created, then the start timecode. Media without a
    /// date come first.
    DateTime,
    /// The bin, then the start timecode.
    Bin,
    /// The scene, the shot, then the take. Media without one come first.
    SceneShot,
    /// The Clip Color, then the start timecode. Media without a color come
    /// first.
    ClipColor,
    /// The media with no fresh proxy, then those with one.
    OnlineStatus,
}

/// How the Media tab shows its items (spec §3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolMode {
    /// Pictures in a grid (the Grid button).
    #[default]
    Thumbnail,
    /// A strip of each one's pictures, as wide as the pool.
    Filmstrip,
    /// A row for each, its details in columns.
    List,
    /// A card for each: a picture that scrubs, a line that follows the sort,
    /// its start timecode, Date Created and camera, its scene, shot and take,
    /// and its name and comment. By `name`, the cards go by first letter
    /// under a heading, and by timecode inside a letter; Source Tape takes
    /// that order. By `date`, they go under a heading for each day. By
    /// `timecode`, they go under a heading for each Date Created, and by
    /// timecode inside a date. By `camera`, `date_time`, `bin`, `scene_shot`,
    /// `clip_color` and `online_status`, they go under a heading for each
    /// value.
    Metadata,
}

/// What a click or a drag on the selected motion path in the viewer does.
/// On a part that a track found, a drag moves the nearest frame and no
/// other frame. A drag of a bend moves the bend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathTool {
    /// A click or a drag on a gap adds a bend there.
    InsertAndModify,
    /// A drag moves a point of the path and adds no bend.
    #[default]
    ModifyOnly,
}

/// What `gui.screenshot` captures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotTarget {
    /// The viewer picture as displayed (works while the window is hidden).
    #[default]
    Viewer,
    /// The whole window (needs it to be visible).
    Window,
}

fn yes() -> bool {
    true
}

fn one_frame() -> i64 {
    1
}

fn insert_mode() -> MoveMode {
    MoveMode::Insert
}

fn one() -> u32 {
    1
}

fn silence_threshold() -> f64 {
    crate::analysis::SILENCE_THRESHOLD
}

fn speech_threshold() -> f64 {
    0.5
}

fn min_speech() -> TimeSpec {
    TimeSpec::Seconds(0.25)
}

fn scene_threshold() -> f64 {
    crate::analysis::SCENE_SCORE
}

fn black_share() -> f64 {
    0.98
}

fn black_min() -> TimeSpec {
    TimeSpec::Seconds(0.5)
}

fn boring_length() -> TimeSpec {
    TimeSpec::Seconds(30.0)
}

fn jump_length() -> TimeSpec {
    TimeSpec::Frames(10)
}

fn storyboard_columns() -> u32 {
    4
}

fn storyboard_width() -> u32 {
    320
}

/// The settings of a generator. A kind refuses a setting that it doesn't have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GeneratorSettings {
    /// A `solid_color`'s color: `#rrggbb`, `#rgb` or a name such as `yellow`.
    /// Default: black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// A `four_color_gradient`'s Center X: -1 is the left edge, 0 the middle
    /// and 1 the right edge. A number past an end takes that end. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_x: Option<f64>,
    /// A `four_color_gradient`'s Center Y: -1 is the top edge, 0 the middle
    /// and 1 the bottom edge. A number past an end takes that end. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_y: Option<f64>,
    /// A `four_color_gradient`'s upper left color. Default: `#ff0000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_left: Option<String>,
    /// A `four_color_gradient`'s upper right color. Default: `#ffff00`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_right: Option<String>,
    /// A `four_color_gradient`'s lower left color. Default: `#0000ff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_left: Option<String>,
    /// A `four_color_gradient`'s lower right color. Default: `#00ffff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_right: Option<String>,
    /// An `ebu_color_bar`'s Level: the percent of its colored bars, `75` or
    /// `100`. Default: `75`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<EbuLevel>,
}

impl GeneratorSettings {
    pub fn named(&self) -> [(&'static str, bool); 8] {
        [
            ("color", self.color.is_some()),
            ("center_x", self.center_x.is_some()),
            ("center_y", self.center_y.is_some()),
            ("upper_left", self.upper_left.is_some()),
            ("upper_right", self.upper_right.is_some()),
            ("lower_left", self.lower_left.is_some()),
            ("lower_right", self.lower_right.is_some()),
            ("level", self.level.is_some()),
        ]
    }
}

/// What to put on the timeline: a media range, a generator, a compound clip or
/// an adjustment clip, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceParams {
    /// Media id (`m1`). Omitted when `tape`, `generator`, `compound`,
    /// `timeline` or `adjustment` is set.
    #[serde(default)]
    pub media: String,
    /// A compound clip of the Media tab (by id or name) as the source. It goes
    /// in as a picture and a sound clip, linked. Its marks (`media.marks.set`
    /// with `compound`) pick the part, as for a media item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// A timeline (by id or name) as the source: it goes in as a nested
    /// timeline, as a compound clip does. Default: its In to Out, else all
    /// of it. The open timeline and a timeline that holds it are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<String>,
    /// Edit the Source Tape In–Out span instead of one media item. Both marks
    /// must be set.
    #[serde(default)]
    pub tape: bool,
    /// Use a generator as the source instead of a media item. The source is
    /// 5 s long and has no sound. The settings below go with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorKind>,
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    /// Use an adjustment clip as the source instead of a media item. The source
    /// is 5 s long and has no sound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// Source range (TimeSpecs relative to the source's start). Default: the
    /// source marks of the media or the compound clip, or all of it. For a
    /// generator or adjustment clip: its 5 s. A range on a generator or
    /// adjustment clip can be longer than 5 s.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// Leave the audio out (Video Only).
    #[serde(default)]
    pub video_only: bool,
    /// Leave the video out (Audio Only).
    #[serde(default)]
    pub audio_only: bool,
    /// The target track. Default: V1, or A1 for audio-only clips
    /// (`edit.append` picks its own audio track for them). The next new
    /// track (`V3` when there are two) is made. The sound of a picture on `Vn`
    /// goes on `An`, linked, and each next sound stream on the next audio
    /// track. On an audio track only the
    /// audio is used. A generator or adjustment clip goes only on a video track.
    #[serde(default)]
    pub track: Option<String>,
    /// With Decompose Compound Clips On Edit on: the timeline track for a
    /// track inside the compound clip, as `{"V2": "V4", "A1": null}`. `null`
    /// leaves that track out. A track that is not named goes on the edit's
    /// track of its kind plus its number minus 1.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inner_tracks: BTreeMap<String, Option<String>>,
    /// The source controls of the track headers: the timeline track for a
    /// track of the source, as `{"A1": "A2", "A2": "A1", "A3": null}`. `null`
    /// leaves that track of the source out, and `"V1": null` leaves out the
    /// picture. `V1` goes on `track` when it is not named. Sound track `An`
    /// goes on the audio track of the picture's number plus n − 1. A track
    /// that is not there is made at the end. With Automatically Create
    /// Tracks on Edit off, that sound track is left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_tracks: BTreeMap<String, Option<String>>,
    /// The source has an Out and no In. With a timeline In and Out, the
    /// source Out goes on the timeline Out, and the timeline marks give the
    /// length.
    #[serde(default)]
    pub backtime: bool,
    /// A part of the Multi Source viewer: the frames left empty before the
    /// clip. `edit.append`, `edit.smart_insert`, `edit.ripple_overwrite` and
    /// `edit.place_on_top` read it. With it, `edit.place_on_top` keeps the
    /// clip's length between timeline marks.
    #[serde(default)]
    pub lead: Option<i64>,
}

/// The source controls at the left of the track headers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceControls {
    /// The tracks of the source that put nothing on the timeline.
    pub off: BTreeSet<String>,
    /// A sound track of the source on the row of another sound track.
    pub rows: BTreeMap<String, String>,
}

fn sound_number(id: &str) -> Option<usize> {
    id.strip_prefix('A')?
        .parse()
        .ok()
        .filter(|&n| n >= 1 && id == format!("A{n}"))
}

impl SourceControls {
    pub fn checked(&self) -> std::result::Result<(), String> {
        if let Some(bad) = self
            .off
            .iter()
            .find(|id| *id != "V1" && sound_number(id).is_none())
        {
            return Err(format!("{bad} is not a track of a source (V1, A1, A2…)"));
        }
        for (from, to) in &self.rows {
            if sound_number(from).is_none() || sound_number(to).is_none() {
                return Err(format!("{from} cannot go on {to}"));
            }
        }
        let named: BTreeSet<&String> = self.rows.keys().collect();
        let taken: BTreeSet<&String> = self.rows.values().collect();
        if named != taken || taken.len() != self.rows.len() {
            return Err("the rows change places: each row that they name takes one track".into());
        }
        Ok(())
    }

    pub fn picture_leads(&self, picture: bool, audio_only: bool, target: Option<&str>) -> bool {
        picture
            && !audio_only
            && !self.off.contains("V1")
            && !target.is_some_and(|t| t.starts_with('A'))
    }

    pub fn rows_of(
        &self,
        picture: bool,
        sounds: usize,
        audio_only: bool,
        target: Option<&str>,
    ) -> Vec<(String, String)> {
        let video = target.filter(|t| t.starts_with('V')).unwrap_or("V1");
        let base = match self.picture_leads(picture, audio_only, target) {
            true => video[1..].parse().unwrap_or(1),
            false => target.and_then(sound_number).unwrap_or(1),
        };
        let own = |n: usize| format!("A{}", base + n - 1);
        let routed = |n: usize| {
            self.rows
                .get(&format!("A{n}"))
                .and_then(|to| sound_number(to))
                .filter(|&m| m <= sounds)
                .map_or_else(|| own(n), own)
        };
        let mut sound: Vec<String> = (1..=sounds).map(routed).collect();
        let unique: BTreeSet<&String> = sound.iter().collect();
        if unique.len() != sound.len() {
            sound = (1..=sounds).map(own).collect();
        }
        let mut out: Vec<(String, String)> = Vec::new();
        if picture {
            out.push(("V1".into(), video.to_string()));
        }
        out.extend(
            sound
                .into_iter()
                .enumerate()
                .map(|(k, row)| (format!("A{}", k + 1), row)),
        );
        out
    }

    pub fn edit_tracks(
        &self,
        picture: bool,
        rows: &[(String, String)],
    ) -> BTreeMap<String, Option<String>> {
        let mut out = BTreeMap::new();
        if picture && self.off.contains("V1") {
            out.insert("V1".to_string(), None);
        }
        for (id, row) in rows.iter().filter(|(id, _)| id.starts_with('A')) {
            if self.off.contains(id) {
                out.insert(id.clone(), None);
            } else if self.rows.contains_key(id) {
                out.insert(id.clone(), Some(row.clone()));
            }
        }
        out
    }

    pub fn swapped(&self, a: &str, b: &str) -> Self {
        let place = |id: &str| self.rows.get(id).cloned().unwrap_or_else(|| id.to_string());
        let (pa, pb) = (place(a), place(b));
        let mut out = self.clone();
        out.rows.insert(a.to_string(), pb);
        out.rows.insert(b.to_string(), pa);
        out.rows.retain(|from, to| from != to);
        out
    }
}

/// A new timeline (File > New Timeline).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineNew {
    /// Default: `Timeline N`, with N one more than the count of timelines,
    /// or the first larger number that no timeline has in its name. A name
    /// that another timeline has is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The bin to put it in. Default: the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    /// Record timecode of its first frame. Default: `01:00:00:00`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc: Option<TimeSpec>,
    /// Video tracks, from 1 to 99. Default: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_tracks: Option<u32>,
    /// Audio tracks, from 0 to 999. Default: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_tracks: Option<u32>,
    /// Its own settings in the place of the project's: each value given
    /// replaces the project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<TimelineFormat>,
}

/// A change to a timeline's settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineSet {
    /// An id like `t2`, or a name. Default: the open timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<String>,
    /// Record timecode of its first frame, e.g. `01:00:00:00`
    /// (`01:00:00;00` drop-frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc: Option<TimeSpec>,
    /// `true`: it uses the project's settings again. `false`: it keeps a
    /// copy of the project's settings as its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_project: Option<bool>,
    /// Its own settings: each value given replaces its own, and a timeline
    /// that uses the project's settings gets its own first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<TimelineFormat>,
    /// What the Export page renders of it: `entire`, `in_out` or
    /// `filtered`. `entire` also clears its In and Out marks. `filtered`
    /// needs a clip filter, and sets the marks at the span of its clips.
    /// A clip filter of `all` or a new mark makes `filtered` into `in_out`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<crate::model::RenderRange>,
    /// The clips that its Thumbnail timeline shows, e.g.
    /// `{"kind": "clip_color", "color": "orange"}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_filter: Option<crate::model::ClipFilter>,
    /// The bus that playback plays, as its id (`B2`): the monitor menu of
    /// the toolbar. Each timeline keeps its own. An export plays its Output
    /// Tracks instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
}

/// Settings of a timeline. The frame rate and drop-frame change only while
/// the timeline has no clips. The size and the color space change at any
/// time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineFormat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
    /// Frame width, from 256 to 32768. A side under 256 sets both sides to
    /// 256. Else a side over 32768 sets both to 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Frame height, from 256 to 32768. A side under 256 sets both sides to
    /// 256. Else a side over 32768 sets both to 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Count record timecode drop-frame: at 29.97, 59.94 and 119.88
    /// (decision D47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_frame: Option<bool>,
    /// The timeline color space (decision D50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_colors: Option<crate::model::TimelineColors>,
    /// How the pictures of its clips go into its frame, for the clips that
    /// follow it: `crop` (at their own size), `fit`, `fill` or `stretch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling: Option<crate::model::Scaling>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSet {
    #[serde(default)]
    pub fps: Option<Rational>,
    /// Frame width, from 256 to 32768. A side under 256 sets both sides to
    /// 256. Else a side over 32768 sets both to 32768.
    #[serde(default)]
    pub width: Option<u32>,
    /// Frame height, from 256 to 32768. A side under 256 sets both sides to
    /// 256. Else a side over 32768 sets both to 32768.
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub channels: Option<u16>,
    #[serde(default)]
    pub ripple_on: Option<bool>,
    /// Position Lock of all tracks: an edit that moves a clip left, right or
    /// to another track, or that ripples, is refused. A delete with `across`
    /// lifts. Replace, slip, roll, Overwrite, a lift and a trim that leaves
    /// a gap still work.
    #[serde(default)]
    pub position_lock: Option<bool>,
    /// Automation Follows Edit: the automation of an audio track goes with
    /// the clips under it when they move, are copied or are deleted.
    #[serde(default)]
    pub automation_follows_edit: Option<bool>,
    /// Write or Trim: how a pass of automation recording writes.
    #[serde(default)]
    pub automation_mode: Option<crate::automation::RecordMode>,
    /// The Touch mode of automation recording.
    #[serde(default)]
    pub automation_touch: Option<crate::automation::Touch>,
    /// On Stop: what a pass of automation recording writes after its stop.
    #[serde(default)]
    pub automation_on_stop: Option<crate::automation::OnStop>,
    /// The Enables: the whole list of the controls that automation
    /// recording writes. An empty list writes none.
    #[serde(default)]
    pub automation_enables: Option<Vec<crate::automation::Param>>,
    /// Count record timecode drop-frame: at 29.97, 59.94 and 119.88 (decision D47).
    /// It changes only while the project has no timelines.
    #[serde(default)]
    pub drop_frame: Option<bool>,
    /// Play fresh proxies in the preview. Export still reads the originals.
    #[serde(default)]
    pub use_proxies: Option<bool>,
    /// The timeline color space: every mix happens in it, and each export
    /// converts to its own colors (decision D50).
    #[serde(default)]
    pub timeline_colors: Option<crate::model::TimelineColors>,
    /// How the pictures of clips go into the frame of each timeline that
    /// uses the project's settings, for the clips that follow it: `crop`
    /// (at their own size, with no resizing), `fit` (the default), `fill`
    /// or `stretch`.
    #[serde(default)]
    pub scaling: Option<crate::model::Scaling>,
    /// The Retime Process of the clips that follow the project: `auto`
    /// (the default), `nearest`, `frame_blend`, `ai_fast`, `ai_slow` or
    /// `macos`. `auto` gives slow motion the AI of the computer that plays
    /// or exports, and Nearest to the rest.
    #[serde(default)]
    pub retime: Option<crate::model::ProjectRetime>,
    /// The upscaler for the media that follow the project:
    /// `auto` (the default: the scaler of macOS on macOS, `ai_fast`
    /// elsewhere), `macos`, `ai_slow`, `ai_fast` or `classic`.
    #[serde(default)]
    pub upscaler: Option<crate::model::ProjectUpscaler>,
    /// The render cache: `off` (the default), `smart` or `user`. It makes
    /// the parts that are slow to make in the background, for the viewer.
    #[serde(default)]
    pub render_cache: Option<crate::model::RenderCache>,
    /// Input LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the pictures
    /// of each clip go through just after their conversion into the timeline
    /// color space, in the viewer and in each export. A media item's own input
    /// LUT replaces it on that media's clips. Gaps, generators, titles and
    /// adjustment clips do not get it. A file that can't be read is refused,
    /// with the reason. An empty path clears it.
    #[serde(default)]
    pub input_lut: Option<PathBuf>,
    /// Output LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the whole
    /// timeline goes through after its subtitles, before each output's colors,
    /// in the viewer and in each export. A file that can't be read is refused,
    /// with the reason. An empty path clears it.
    #[serde(default)]
    pub output_lut: Option<PathBuf>,
    /// Video Monitor LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the
    /// monitored picture goes through after every other step. It is only for
    /// monitoring: no export, render cache or proxy gets it. The viewer of the
    /// Color page shows it while the Color Viewer LUT follows it. A file that
    /// can't be read is refused, with the reason. An empty path clears it.
    #[serde(default)]
    pub video_monitor_lut: Option<PathBuf>,
    /// Color Viewer LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the
    /// viewer of the Color page goes through after every other step, in place
    /// of the Video Monitor LUT. The other viewers and the exports do not get
    /// it. An empty path gives that viewer no LUT. A file that can't be read is
    /// refused, with the reason.
    #[serde(default)]
    pub color_viewer_lut: Option<PathBuf>,
    /// The Color Viewer LUT follows the Video Monitor LUT again, as in a new
    /// project. Not with `color_viewer_lut`.
    #[serde(default)]
    pub color_viewer_follows: bool,
    /// Scopes LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the scopes
    /// read the picture through. Nothing else gets it. An empty path makes the
    /// scopes read the picture as it is, as in a new project. A file that
    /// can't be read is refused, with the reason.
    #[serde(default)]
    pub scopes_lut: Option<PathBuf>,
    /// The scopes read the picture through the Video Monitor LUT. Not with
    /// `scopes_lut`.
    #[serde(default)]
    pub scopes_follow: bool,
    /// The `start` and `end` that each new keyframe of a grade gets, each
    /// from 0 to 10. Usual: 1 and 1.
    #[serde(default)]
    pub dynamics_profile: Option<crate::model::DynamicsProfile>,
    /// The names of the node stack layers of each clip grade, layer 1
    /// first: 1 to 8 names, which give the number of layers. A shorter
    /// list keeps the grades of the layers that it drops. They do not act
    /// until a longer list gives them back. Usual: `["L1"]`.
    #[serde(default)]
    pub node_stack_layers: Option<Vec<String>>,
    /// The Target Loudness Level in LUFS, from -30 to 0: the loudness that
    /// the loudness meter shows as 0 LU. Usual: -23.
    #[serde(default)]
    pub target_loudness: Option<f64>,
    /// The scale of the loudness meter: `ebu9` (the usual: 18 LU under the
    /// target to 9 LU over it) or `ebu18` (36 LU under to 18 LU over).
    #[serde(default)]
    pub loudness_scale: Option<crate::model::LoudnessScale>,
    /// Apply Grades Using: how Apply Grade of a still gives its keyframes:
    /// `none` (the usual), `source_timecode` or `start_frames`.
    #[serde(default)]
    pub apply_keys: Option<crate::model::ApplyKeys>,
    /// Preserve Number Of Nodes, from 0 to 10: an applied grade keeps the
    /// nodes 1 to this number of each clip. Usual: 0.
    #[serde(default)]
    pub preserve_nodes: Option<u8>,
    /// The names that the Version Name dialog offers, ten at most. Each
    /// name loses its spaces at its ends, and an empty name drops out.
    #[serde(default)]
    pub version_names: Option<Vec<String>>,
    /// The clips that come onto a timeline from now on use remote versions
    /// of their grades, not local versions.
    #[serde(default)]
    pub remote_versions: Option<bool>,
    /// Download the models of the Retime Process and the upscaler that the
    /// timeline then uses, if this computer doesn't have them yet.
    #[serde(default)]
    pub download: bool,
    /// Filler words of this project, per language code (`{"en": ["um",
    /// "uh"]}`): a list replaces the preferences' or built-in one for that
    /// language, `null` goes back to them.
    #[serde(default)]
    pub fillers: Option<std::collections::BTreeMap<String, Option<Vec<String>>>>,
    /// Project Camera Raw settings for CinemaDNG and Blackmagic RAW.
    #[serde(default)]
    pub camera_raw: Option<Box<crate::camera_raw::ProjectCameraRaw>>,
}

/// A change to an effect: each value given replaces its own. Every value of
/// every kind of effect is here, and each kind takes its own
/// (`ops::effect::set`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectChange {
    /// Off, the effect stays on the clip and does nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// How much of the effect shows, from 0 (the picture as it comes in) to
    /// 1 (all of the effect).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Off, the picture keeps its own shape, and the clear area around it
    /// counts as black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_alpha: Option<bool>,
    /// On, the render cache renders the frames of the effect, in its Smart
    /// mode and in its User mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_cache: Option<bool>,
    /// A mask window that limits where the effect applies, optionally
    /// following a tracked motion path; null removes it.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub mask: Option<Option<Box<EffectMaskSet>>>,
    #[serde(flatten)]
    pub values: KindChange,
}

/// A change to a node of a composition: each value given replaces its own.
/// Every value of every tool is here, and each tool takes its own
/// (`ops::comp::set`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeChange {
    /// On, the node does nothing: it passes on what comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass_through: Option<bool>,
    /// On, the values of the node do not change until it is unlocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// How much of a `blur`, an `effect`, a `merge` or a `tracker` shows,
    /// from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// On, with a mask on its effect mask, a tool works on the full picture,
    /// and its picture is then multiplied by the masks and by its `blend`:
    /// outside the masks, it is clear. With no mask, and on a `tracker`, it
    /// changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiply_by_mask: Option<bool>,
    /// With a picture on the effect mask input of a tool: the channel of
    /// the picture that gives the mask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_channel: Option<MaskChannel>,
    /// With a picture on the effect mask input of a tool: `[low, high]`,
    /// low at most high. The mask is (level - low) / (high - low).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_range: Option<[f64; 2]>,
    /// With a picture on the effect mask input of a tool: `[black, white]`.
    /// White on keeps the mask at 1 at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_clip: Option<[bool; 2]>,
    /// Its place in the node editor, `[x, y]` in node widths and heights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// A blur's shape, or how a mask's soft edge blurs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// Off, a blur's `y_size` sets the blur down, and the `y_scale` of a
    /// `fast_noise` sets how fine it is down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_xy: Option<bool>,
    /// Without `lock_xy`, how much a blur blurs down, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_size: Option<f64>,
    /// How many boxes a `multi_box` blur or soft edge uses, from 1 to 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// What a blur takes from beyond the edges of the picture, or where a
    /// mask is made: `none` or `frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
    /// Which of red, green, blue and alpha a blur blurs, `[r, g, b, a]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<[bool; 4]>,
    /// How strong a mask is, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// How soft a mask's edge is, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    /// How far a mask's edge moves out, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    /// How a mask joins its own mask with the masks on its effect mask input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_mode: Option<PaintMode>,
    /// Off, a mask is only a band about its edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid: Option<bool>,
    /// Off, the viewer shows no handles of a mask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_view_controls: Option<bool>,
    /// The width of an ellipse or a rectangle mask, or of the text box or
    /// the circle of a `text_plus`, as a part of the width of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of an ellipse or a rectangle mask, or of the text box of
    /// a `text_plus`, as a part of the height of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Degrees an ellipse or a rectangle mask, the foreground of a merge,
    /// the text of a `text_plus` or the noise of a `fast_noise` is turned
    /// counterclockwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// On, a merge mirrors its foreground left to right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_horizontal: Option<bool>,
    /// On, a merge mirrors its foreground top to bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_vertical: Option<bool>,
    /// On, a merge moves, turns and sizes its foreground the other way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert_transform: Option<bool>,
    /// On, a merge or a tracker gives its picture as made. Off, the next
    /// merge or tracker reads its moved picture through the two transforms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flatten_transform: Option<bool>,
    /// What lies around the foreground of a merge, or around the moved
    /// picture of a tracker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<MergeEdges>,
    /// How a merge reads its foreground between its pixels, or a tracker
    /// its moved picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_method: Option<FilterMethod>,
    /// The window of a `sinc` or a `bessel` filter of a merge or a tracker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_method: Option<WindowMethod>,
    /// The math that a merge or a tracker puts its foreground on its
    /// background with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_mode: Option<ApplyMode>,
    /// Which parts of the two pictures a `normal` or `screen` merge keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<MergeOperator>,
    /// From 0 to 1. At 0, a merge or a tracker multiplies the colors of its
    /// foreground by its alpha first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtractive_additive: Option<f64>,
    /// What a merge multiplies the alpha of its foreground by, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_gain: Option<f64>,
    /// How much less the alpha of the foreground of a merge covers its
    /// background, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn_in: Option<f64>,
    /// On, a `normal` or a `screen` merge counts an alpha above 1 as 1
    /// where the foreground covers the background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamp_coverage: Option<bool>,
    /// The width that the center of a merge is shown in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_width: Option<f64>,
    /// The height that the center of a merge is shown in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height: Option<f64>,
    /// On, the reference size of a merge is the size of the picture of the
    /// clip. Turned off, the reference width and height keep that size,
    /// unless this change gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_resolution: Option<bool>,
    /// On, a merge orders its two pictures by their depth channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_merge: Option<bool>,
    /// What the depth merge of a merge adds to the depth of its foreground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_z_offset: Option<f64>,
    /// As `subtractive_additive`, for the background pixels in front in the
    /// depth merge of a merge, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_subtractive_additive: Option<f64>,
    /// The text of a `text_plus`. A line break starts a new line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The font family of a `text_plus`. An empty name gives the usual font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The face of the font family of a `text_plus`, for example `Bold
    /// Italic`. An empty name gives the usual face, `Bold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// The space between two characters of a `text_plus` grows by
    /// (tracking - 1) x its size x the width of the picture, from -1000000
    /// to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// How far apart the lines of a `text_plus` are, as a part of the line
    /// height of its font, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// The point of the text of a `text_plus` that goes on its center, down:
    /// -1 the top of the block, 0 its middle, 1 the last baseline. In a text
    /// box, where the lines lie down the box: -1 at its top, 1 at its bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_anchor: Option<f64>,
    /// The point of each line of a `text_plus` that goes on its center,
    /// across: -1 its start, 0 its middle, 1 its end. In a text box, where
    /// each line lies across the box: -1 at its left side, 1 at its right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_anchor: Option<f64>,
    /// How far the lines of a `text_plus` in a text box spread down to
    /// fill the box, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_justify: Option<f64>,
    /// How far each line of a `text_plus` in a text box spreads across to
    /// fill the box, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_justify: Option<f64>,
    /// How the lines of a `text_plus` lie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_type: Option<TextLayout>,
    /// On, the lines of a `text_plus` in a text box break at spaces to fit
    /// its width. A word wider than the box breaks between its letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_to_box: Option<bool>,
    /// On, a `text_plus` in a text box draws only the characters that are
    /// fully inside the box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_to_box: Option<bool>,
    /// How the characters of a `text_plus` fit along its circle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_characters: Option<FitCharacters>,
    /// How large the laid out text of a `text_plus` is, about its center,
    /// from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_size: Option<f64>,
    /// The points of the path of a `text_plus`, each `[in handle, point,
    /// out handle]`, each `[x, y]` in picture widths and heights from its
    /// center, y up, at most 128 points. An empty list removes the path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<CurvePoint>>,
    /// Where the anchor of a `text_plus` lies along its path, as a part of
    /// the length of the path, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_on_path: Option<f64>,
    /// Each space between two words of a `text_plus` grows by (word spacing
    /// - 1) × its own width, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_spacing: Option<f64>,
    /// The move of the axis of each character of a `text_plus`, `[x, y]` in
    /// picture widths, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_pivot: Option<[f64; 2]>,
    /// Degrees each character of a `text_plus` turns counterclockwise about its
    /// axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_angle: Option<f64>,
    /// How far each character of a `text_plus` slants to the left, per its
    /// height above its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_shear_x: Option<f64>,
    /// How far each character of a `text_plus` slants down, per its distance to
    /// the right of its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_shear_y: Option<f64>,
    /// How wide each character of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_size_x: Option<f64>,
    /// How high each character of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_size_y: Option<f64>,
    /// The move of the axis of each word of a `text_plus`, `[x, y]` in picture
    /// widths, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_pivot: Option<[f64; 2]>,
    /// Degrees each word of a `text_plus` turns counterclockwise about its
    /// axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_angle: Option<f64>,
    /// How far each word of a `text_plus` slants to the left, per its height
    /// above its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_shear_x: Option<f64>,
    /// How far each word of a `text_plus` slants down, per its distance to the
    /// right of its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_shear_y: Option<f64>,
    /// How wide each word of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_size_x: Option<f64>,
    /// How high each word of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_size_y: Option<f64>,
    /// The move of the axis of each line of a `text_plus`, `[x, y]` in picture
    /// widths, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_pivot: Option<[f64; 2]>,
    /// Degrees each line of a `text_plus` turns counterclockwise about its
    /// axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_angle: Option<f64>,
    /// How far each line of a `text_plus` slants to the left, per its height
    /// above its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_shear_x: Option<f64>,
    /// How far each line of a `text_plus` slants down, per its distance to the
    /// right of its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_shear_y: Option<f64>,
    /// How wide each line of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_size_x: Option<f64>,
    /// How high each line of a `text_plus` is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_size_y: Option<f64>,
    /// How far a `text_plus` goes away from the viewer, in picture widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_z: Option<f64>,
    /// The viewer looks at the center of a `text_plus` from 1 / perspective
    /// picture widths in front of it. At 0 the depth of a point does not
    /// move it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<f64>,
    /// The order of the three turns of a `text_plus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_order: Option<RotationOrder>,
    /// The order in which the shading elements of a `text_plus` draw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<SortBy>,
    /// How far the axis of each character of a `text_plus` moves away from the
    /// viewer, in picture widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_pivot_z: Option<f64>,
    /// Degrees each character of a `text_plus` turns about the line across its
    /// axis. At 90 its top goes away from the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_x_rotation: Option<f64>,
    /// Degrees each character of a `text_plus` turns about the line up through
    /// its axis. At 90 its right side comes toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_y_rotation: Option<f64>,
    /// The order of the three turns of each character of a `text_plus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_rotation_order: Option<RotationOrder>,
    /// How far the axis of each word of a `text_plus` moves away from the
    /// viewer, in picture widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_pivot_z: Option<f64>,
    /// Degrees each word of a `text_plus` turns about the line across its
    /// axis. At 90 its top goes away from the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_x_rotation: Option<f64>,
    /// Degrees each word of a `text_plus` turns about the line up through
    /// its axis. At 90 its right side comes toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_y_rotation: Option<f64>,
    /// The order of the three turns of each word of a `text_plus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_rotation_order: Option<RotationOrder>,
    /// How far the axis of each line of a `text_plus` moves away from the
    /// viewer, in picture widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_pivot_z: Option<f64>,
    /// Degrees each line of a `text_plus` turns about the line across its
    /// axis. At 90 its top goes away from the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_x_rotation: Option<f64>,
    /// Degrees each line of a `text_plus` turns about the line up through
    /// its axis. At 90 its right side comes toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_y_rotation: Option<f64>,
    /// The order of the three turns of each line of a `text_plus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_rotation_order: Option<RotationOrder>,
    /// The shading element of a `text_plus` that `color`, `opacity` and the
    /// values of its element change, from 1 to 8. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<u8>,
    /// On, the shading element draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The name of the shading element. An empty name gives its usual name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_name: Option<String>,
    /// What the shading element draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    /// The width of the outline of the shading element, as a part of the
    /// size of the text x the width of the picture, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// On, the outline of the shading element keeps only its half outside
    /// the edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_only: Option<bool>,
    /// How the corners of the outline of the shading element, or the sharp
    /// corners of a rectangle mask whose edge moves out, are drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// What one border of the shading element goes around.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_level: Option<BorderLevel>,
    /// How far the left and the right side of each border of the shading
    /// element move out, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_horizontal: Option<f64>,
    /// How far the top and the bottom of each border of the shading element
    /// move out, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_vertical: Option<f64>,
    /// How round the corners of each border of the shading element are,
    /// from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// How soft the shading element is across, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_x: Option<f64>,
    /// How soft the shading element is down, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_y: Option<f64>,
    /// Makes the soft shading element brighter, × 1 ÷ (1 − this), from 0
    /// to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_glow: Option<f64>,
    /// How much of the soft shading element shows over the sharp one, from
    /// 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_blend: Option<f64>,
    /// How far the shading element moves, `[x, y]` as parts of the size of
    /// the text x the width of the picture, up, each from -1000000 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_offset: Option<[f64; 2]>,
    /// How far the shading element moves away from the viewer, as a part of
    /// the size of the text x the width of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_offset_z: Option<f64>,
    /// The move of the axis of each character of the shading element, `[x,
    /// y]` as parts of the size of the text x the width of the picture, up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_pivot: Option<[f64; 2]>,
    /// How far the axis of each character of the shading element moves away
    /// from the viewer, as a part of the size of the text x the width of the
    /// picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_pivot_z: Option<f64>,
    /// Degrees each character of the shading element turns counterclockwise
    /// about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_angle: Option<f64>,
    /// Degrees each character of the shading element turns about the line
    /// across its axis. At 90 its top goes away from the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_x_rotation: Option<f64>,
    /// Degrees each character of the shading element turns about the line up
    /// through its axis. At 90 its right side comes toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_y_rotation: Option<f64>,
    /// How far each character of the shading element slants to the left, per
    /// its height above its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_shear_x: Option<f64>,
    /// How far each character of the shading element slants down, per its
    /// distance to the right of its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_shear_y: Option<f64>,
    /// How wide each character of the shading element is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_size_x: Option<f64>,
    /// How high each character of the shading element is, about its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_size_y: Option<f64>,
    /// How the shading element is colored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_type: Option<ColorType>,
    /// What one gradient of the shading element spans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_level: Option<MappingLevel>,
    /// Turns the gradient of the shading element counterclockwise about the
    /// middle of its box, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_angle: Option<f64>,
    /// Makes the gradient of the shading element longer about the middle of
    /// its box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_size: Option<f64>,
    /// Makes the gradient of the shading element longer along its own line,
    /// or its image higher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_aspect: Option<f64>,
    /// How the picture of an image shading element fits its box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_mapping: Option<ShadingMapping>,
    /// How an image shading element reads its picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sampling: Option<ImageSampling>,
    /// What an image shading element shows past the edges of its picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_edges: Option<ImageEdges>,
    /// The place of the shading element in the stack, from -1000000 to
    /// 1000000. A higher priority draws over a lower one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<f64>,
    /// Degrees a polygon mask is turned counterclockwise, first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_rotation: Option<f64>,
    /// Degrees a polygon mask is tilted about its horizontal axis, second.
    /// Degrees a `text_plus` turns about the line across its center: at 90
    /// its top goes away from the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees a polygon mask is tilted about its vertical axis, last.
    /// Degrees a `text_plus` turns about the line up through its center: at
    /// 90 its right side comes toward the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// How round the corners of a rectangle mask are, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f64>,
    /// Which parts a polygon mask whose sides cross covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_method: Option<FillMethod>,
    /// The corners of a polygon mask, each `[x, y]` from its middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
    /// The output of a tracker that the node's center follows, as
    /// `{"tracker": "Tracker1", "pattern": 1}` for the offset position of a
    /// pattern, or `{"tracker": "Tracker1", "output": "steady_position"}`
    /// for an output of the whole tracker. With `"size": true`, a mask also
    /// grows, shrinks and turns with the box of the pattern. The node's own
    /// center goes to its usual value. A node with keyframes on its center
    /// is an error. Null stops it, with `frame`: the center then keeps the
    /// point that it follows on that frame.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub connect: Option<Option<Connect>>,
    /// The numbers of the node that follow outputs of trackers, as
    /// `[{"value": "angle", "tracker": "Tracker1", "output":
    /// "steady_angle"}]`. The list takes the place of the old one. Each new
    /// number goes to its usual value, and a number with keyframes is an
    /// error. A number that leaves the list needs `frame`: it keeps its
    /// value on that frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_numbers: Option<Vec<NumberConnect>>,
    /// The pattern of a tracker that the pattern values change, from 1.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// The new name of the pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_name: Option<String>,
    /// Off, the track buttons of the effects page pass over the pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_enabled: Option<bool>,
    /// The middle of the box of the pattern, `[x, y]` as fractions of the
    /// picture from its bottom left. On a `frame` where the path of the
    /// pattern has a box, it changes the path on that frame only. Before
    /// or after a tracked path, it changes the first or the last sample.
    /// Elsewhere, it moves the own box of the pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_center: Option<[f64; 2]>,
    /// The width of the box of the pattern, from 0.001 to 0.5. It changes
    /// the box in the same way as `pattern_center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_width: Option<f64>,
    /// The height of the box of the pattern, from 0.001 to 0.5. It changes
    /// the box in the same way as `pattern_center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_height: Option<f64>,
    /// On, `pattern_center`, `pattern_width` and `pattern_height` move the
    /// own box of a `point` pattern, as a drag of its handle does, also on
    /// a frame of its path. The path stays. The request must give `frame`.
    /// The Select Time of the pattern becomes `frame`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pattern_handle: bool,
    /// How far the point that a node follows is from the middle of the
    /// pattern, `[x, y]` as fractions of the picture, up. Each from -1000000
    /// to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_offset: Option<[f64; 2]>,
    /// The width of the search area of a `point` pattern, from 0.001 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_width: Option<f64>,
    /// The height of the search area of a `point` pattern, from 0.001 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_height: Option<f64>,
    /// The channel in which a track of a `point` pattern looks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_channel: Option<PatternChannel>,
    /// On, a tracker gets a new `model` pattern at the end of its list, with
    /// `frame` as its Select Time. Its
    /// name is `Pattern` and the count of the patterns that the tracker has
    /// made, also the deleted ones. Thus a deleted number does not come
    /// again. Its place follows the same count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_pattern: bool,
    /// On, a tracker gets a new `point` pattern at the end of its list, with
    /// `frame` as its Select Time. Its
    /// name is `Point` and the count of the patterns that the tracker has
    /// made, also the deleted ones. Thus a deleted number does not come
    /// again. Its place follows the same count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_point: bool,
    /// On, the pattern goes from the tracker. A node that follows it then
    /// has its own center again. A later pattern keeps its nodes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove_pattern: bool,
    /// What a tracker does with its pictures. A `corner_positioning` or a
    /// `perspective_positioning` adds `model` patterns to a tracker with
    /// fewer than four, until it has four.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<TrackerOperation>,
    /// Which pictures the `match_move` of a tracker moves and gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<TrackerMerge>,
    /// Off, the `match_move` of a tracker does not follow the move of the
    /// pivot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_position: Option<bool>,
    /// Off, the `match_move` of a tracker does not follow the turn of the
    /// patterns about the pivot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_rotation: Option<bool>,
    /// Off, the `match_move` of a tracker does not follow the change of the
    /// distances of the patterns from the pivot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_scaling: Option<bool>,
    /// How the `corner_positioning` or the `perspective_positioning` of a
    /// tracker maps the foreground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_type: Option<MappingType>,
    /// The patterns at the top left, top right, bottom left and bottom
    /// right corner of the `corner_positioning` or the
    /// `perspective_positioning` of a tracker, by their numbers in the list,
    /// from 1 to 256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<[u32; 4]>,
    /// The point that the `match_move` of a tracker turns and sizes about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_type: Option<PivotType>,
    /// The pattern of a `selected` pivot, by its number in the list, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_tracker: Option<u32>,
    /// A `manual` pivot, `[x, y]` as fractions of the picture from its
    /// bottom left, each from -10 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,
    /// Where the `match_move` of a tracker leaves the pictures where they
    /// are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_time: Option<ReferenceTime>,
    /// The frame of the composition of a `custom` reference time, from
    /// -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_time: Option<f64>,
    /// How many places between the ends of a path the smooth path of a
    /// `start_end` reference time goes through, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intermediate_points: Option<u32>,
    /// Over how many frames the weight of a pattern with a shorter path
    /// goes from 0 to 1, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_frames: Option<f64>,
    /// How a track of a tracker takes the picture of a `point` pattern
    /// again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_mode: Option<AdaptiveMode>,
    /// The most that the picture of a `point` pattern can change on a frame
    /// for `best_match` to take it again, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_tolerance: Option<f64>,
    /// Where a track of a tracker puts the new part of a path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_center: Option<PathCenter>,
    /// The values of Find of a tracker, in place of those it has, as
    /// `{"subject": "person", "start": 0.6}`. `motion.find` takes each value
    /// that its request leaves out from them. `{}` gives the usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub find: Option<FindValues>,
    /// Take the tracked samples of the pattern off: `start` takes those
    /// before `frame`, `end` those after `frame`, and `all` takes each.
    /// The box on `frame` stays as it was. With no sample left, the pattern
    /// has no path, and it goes back to its own box. `all` with `frame`
    /// first moves the middle of the own box to the path on `frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_trim: Option<PatternTrim>,
    /// How the colors of a `background` fill its picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<BackgroundFill>,
    /// The top left color of a `background`, `[r, g, b, a]`, each from
    /// -1000000 to 1000000. It is the color of `solid_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_left: Option<[f64; 4]>,
    /// The top right color of a `background`, as `top_left`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_right: Option<[f64; 4]>,
    /// The bottom left color of a `background`, as `top_left`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_left: Option<[f64; 4]>,
    /// The bottom right color of a `background`, as `top_left`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_right: Option<[f64; 4]>,
    /// The form of the gradient of a `background`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_type: Option<GradientType>,
    /// Where the gradient of a `background` starts, `[x, y]` as fractions
    /// of the picture from its bottom left, each from -10 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<[f64; 2]>,
    /// Where the gradient of a `background` ends, as `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<[f64; 2]>,
    /// The colors of the gradient of a `background`, a `fast_noise` or a
    /// shading element of a `text_plus`, from 2 to 64 stops. They replace all
    /// the stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stops: Option<Vec<GradientStop>>,
    /// How the gradient of a `background` or a `fast_noise` blends the
    /// colors between two stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation_space: Option<InterpolationSpace>,
    /// What the gradient of a `background` or a `fast_noise` shows past
    /// its ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<GradientRepeat>,
    /// The samples of the gradient of a `background` or a `fast_noise` in
    /// each pixel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_pixel: Option<SubPixel>,
    /// The size of the picture of a `background` or a `fast_noise`. Each
    /// value given replaces its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageChange>,
    /// On, a `fast_noise` has hard lines along some of its contours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discontinuous: Option<bool>,
    /// On, the level of a `fast_noise` before `brightness` is taken from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverted: Option<bool>,
    /// The layers of finer noise of a `fast_noise`, from 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<f64>,
    /// Half of it is added to the level of a `fast_noise`, from -1000 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    /// Scales the noise of a `fast_noise` before `brightness`, from -1000 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// How fine a `fast_noise` is: its cells across the width of the
    /// picture, from 0 to 1000000. With `lock_xy`, the cells are square.
    /// On a `plasma`, it is the size of all its rings, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Without `lock_xy`, the cells of a `fast_noise` up a distance of one
    /// width of the picture, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_scale: Option<f64>,
    /// Moves a `fast_noise` along a third axis, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe: Option<f64>,
    /// Added to the `seethe` of a `fast_noise` on each frame, from -1000000
    /// to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe_rate: Option<f64>,
    /// How the level of a `fast_noise` becomes a color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coloring: Option<NoiseColoring>,
    /// The color at level 0 of a `two_color` `fast_noise`, as `top_left`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color1: Option<[f64; 4]>,
    /// The color at level 1 of a `two_color` `fast_noise`, as `top_left`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<[f64; 4]>,
    /// How a `plasma` joins the values of its circles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle_operation: Option<PlasmaOperation>,
    /// The form of the rings of circle 1 of a `plasma`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle1_shape: Option<CircleShape>,
    /// The middle of circle 1 of a `plasma`, as `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle1_center: Option<[f64; 2]>,
    /// The size of the rings of circle 1 of a `plasma`: 2 makes them twice
    /// as wide. From 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle1_scale: Option<f64>,
    /// The form of the rings of circle 2 of a `plasma`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle2_shape: Option<CircleShape>,
    /// The middle of circle 2 of a `plasma`, as `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle2_center: Option<[f64; 2]>,
    /// The size of the rings of circle 2 of a `plasma`: 2 makes them twice
    /// as wide. From 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle2_scale: Option<f64>,
    /// The form of the rings of circle 3 of a `plasma`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle3_shape: Option<CircleShape>,
    /// The middle of circle 3 of a `plasma`, as `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle3_center: Option<[f64; 2]>,
    /// The size of the rings of circle 3 of a `plasma`: 2 makes them twice
    /// as wide. From 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle3_scale: Option<f64>,
    /// The form of the rings of circle 4 of a `plasma`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle4_shape: Option<CircleShape>,
    /// The middle of circle 4 of a `plasma`, as `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle4_center: Option<[f64; 2]>,
    /// The size of the rings of circle 4 of a `plasma`: 2 makes them twice
    /// as wide. From 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle4_scale: Option<f64>,
    /// Added to the phase of each channel of a `plasma`, from -1000000 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f64>,
    /// The phase of red of a `plasma` or a `mandelbrot`, from -1000000 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_phase: Option<f64>,
    /// The phase of green, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_phase: Option<f64>,
    /// The phase of blue, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_phase: Option<f64>,
    /// The phase of the alpha, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_phase: Option<f64>,
    /// The point of the plane at the middle of a `mandelbrot` across, from
    /// -3 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_position: Option<f64>,
    /// The point of the plane at the middle of a `mandelbrot` up, from -2.1
    /// to 2.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_position: Option<f64>,
    /// How large a `mandelbrot` shows, from 1 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    /// The distance from 0 at which a point leaves a `mandelbrot`, from 2 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape_limit: Option<f64>,
    /// The most steps of a point of a `mandelbrot`, from 1 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<f64>,
    /// How the steps of a point of a `mandelbrot` become its level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_method: Option<MandelbrotGradient>,
    /// How wide the blend of a `mandelbrot` from the set to the outside is,
    /// from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_curve: Option<f64>,
    /// How many times red of a `mandelbrot` repeats over the levels, from
    /// -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_repetitions: Option<f64>,
    /// How many times green repeats, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_repetitions: Option<f64>,
    /// How many times blue repeats, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_repetitions: Option<f64>,
    /// How many times the alpha repeats, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_repetitions: Option<f64>,
    /// The latitude of a `day_sky`, in degrees north, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    /// The longitude of a `day_sky`, in degrees, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    /// The hour of the day of a `day_sky`, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    /// How hazy the air of a `day_sky` is: 0 is clear and 1 is hazy. From 0
    /// to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbidity: Option<f64>,
    /// The mean light of a `day_sky` before its tone map, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    /// Multiplies the light of a `day_sky` near the horizon, from 0 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_brightness: Option<f64>,
    /// Multiplies how fast the light of a `day_sky` changes toward the
    /// horizon, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_luminance: Option<f64>,
    /// Multiplies the light of a `day_sky` near the sun, from 0 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_intensity: Option<f64>,
    /// Multiplies the width of the light of a `day_sky` near the sun, from
    /// 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_width: Option<f64>,
    /// Multiplies the backscattered light of a `day_sky`, from 0 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backscattered_light: Option<f64>,
    /// The day of the month of a `day_sky`, from 1 to 31.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u8>,
    /// The month of a `day_sky`, from 1 (January) to 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<u8>,
    /// On, a tone map brings the light of a `day_sky` into 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_mapping: Option<bool>,
    #[serde(flatten)]
    pub values: KindChange,
}

/// A change to the size of the picture that a node makes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageChange {
    /// On, the picture has the size of the clip's own picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_resolution: Option<bool>,
    /// Without `auto_resolution`, the width in pixels, from 1 to 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Without `auto_resolution`, the height in pixels, from 1 to 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// The samples of a pattern that `pattern_trim` takes off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternTrim {
    /// The samples before `frame`.
    Start,
    /// Each sample.
    All,
    /// The samples after `frame`.
    End,
}

/// An input of a node of a composition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeInput {
    /// The picture that comes in: the background of a merge.
    #[default]
    Input,
    /// The mask that limits where the tool works.
    EffectMask,
    /// The picture that a merge puts over its background.
    Foreground,
    /// The mask that sets the detail of a fast noise.
    DetailMap,
    /// The mask that sets the level of a fast noise.
    BrightnessMap,
    /// The picture that fills shading element 1 of a text_plus.
    #[serde(rename = "color_image_1")]
    ColorImage1,
    /// The picture that fills shading element 2 of a text_plus.
    #[serde(rename = "color_image_2")]
    ColorImage2,
    /// The picture that fills shading element 3 of a text_plus.
    #[serde(rename = "color_image_3")]
    ColorImage3,
    /// The picture that fills shading element 4 of a text_plus.
    #[serde(rename = "color_image_4")]
    ColorImage4,
    /// The picture that fills shading element 5 of a text_plus.
    #[serde(rename = "color_image_5")]
    ColorImage5,
    /// The picture that fills shading element 6 of a text_plus.
    #[serde(rename = "color_image_6")]
    ColorImage6,
    /// The picture that fills shading element 7 of a text_plus.
    #[serde(rename = "color_image_7")]
    ColorImage7,
    /// The picture that fills shading element 8 of a text_plus.
    #[serde(rename = "color_image_8")]
    ColorImage8,
}

/// A change to the values of an effect's kind: each value given replaces
/// its own. Every value of every kind is here, and each kind takes its own
/// (`ops::effect::set`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KindChange {
    /// A Gaussian Blur's strength, from 0 (none) to 1; with `split`, across.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// A Gaussian Blur across and down at strengths of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<bool>,
    /// With `split`, a Gaussian Blur's strength down, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_strength: Option<f64>,
    /// A Gaussian Blur across on red, green, blue and alpha, `[r, g, b, a]`,
    /// each a multiple of its spread from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_channels: Option<Vec<f64>>,
    /// A Gaussian Blur down on red, green, blue and alpha, `[r, g, b, a]`,
    /// each a multiple of its spread from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_channels: Option<Vec<f64>>,
    /// What a blur takes from beyond the frame's edges. On a Mosaic Blur it
    /// does not change the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    /// How many cells a Mosaic Blur has, from 0.1 (few, large) to 4000. A
    /// cell is 2 × √(the picture's width × its height, on the frame) / this
    /// high.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_frequency: Option<f64>,
    /// A Mosaic Blur's Smooth Strength, from 0 to 1. It does not change the
    /// picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_strength: Option<f64>,
    /// The shape of a Mosaic Blur's cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_shape: Option<CellShape>,
    /// The size of the box that makes the color of a Mosaic Blur's cell, in
    /// cells, from 0 (the one pixel at its middle) to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliasing: Option<f64>,
    /// Moves a Mosaic Blur's cells to the right by this many half cells,
    /// from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_offset: Option<f64>,
    /// Moves a Mosaic Blur's cells up by this many half cells, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_offset: Option<f64>,
    /// The width of a Mosaic Blur's cell over its height, from 0.001 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// The point a Mosaic Blur's cells line up on, `[x, y]` as fractions of
    /// the picture on the frame from its bottom left, each from -1000000 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Vec<f64>>,
    /// A Mosaic Blur at twice the size, then the mean of each 2 × 2, for
    /// clean lines between the cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antialias: Option<bool>,
    /// On, a Mosaic Blur's cell also takes the mean of the alpha. Off, the
    /// picture keeps its own alpha and the cells keep their colors, so a
    /// clear part adds its cell's color to the tracks below. Off, a Gaussian
    /// Blur node does not blur the alpha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_alpha: Option<bool>,
    /// With `blur_alpha` on, only a Mosaic Blur's cell with no clear part in
    /// its box stays, with an alpha of 1. Elsewhere the alpha is 0, and the
    /// picture's own colors add to the tracks below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole_cells: Option<bool>,
    /// What a Glow gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<GlowOutput>,
    /// How a Glow uses the picture's alpha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_alpha: Option<GlowAlpha>,
    /// The code value where a Glow's channel starts to shine, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// With `input_alpha` `is_source`, the alpha where a Glow's picture starts
    /// to shine, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_threshold: Option<f64>,
    /// How wide a Glow is, from 0 to 10. The Inspector goes to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// Multiplies a Glow's spread across by 1 + this and down by 1 − this,
    /// from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hv_ratio: Option<f64>,
    /// A Glow's spread on red, green and blue, `[r, g, b]`, each a multiple
    /// from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_spread: Option<Vec<f64>>,
    /// How bright a Glow is, from 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f64>,
    /// The gamma of a Glow, from 0.1 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f64>,
    /// The colorfulness of a Glow, from 0 to 10. On a Film Grain, how much
    /// the grain differs on red, green and blue, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Multiplies a Glow's red, green and blue, `[r, g, b]`, each from 0 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_filter: Option<Vec<f64>>,
    /// Adds a second glow to a Glow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<bool>,
    /// How bright a Glow's second glow is, from 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_gain: Option<f64>,
    /// How wide a Glow's second glow is, from 0 to 3. Its sigma is 3 times
    /// that of a `spread` of the same value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_spread: Option<f64>,
    /// Multiplies the red, green and blue of a Glow's second glow, `[r, g,
    /// b]`, each from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_color: Option<Vec<f64>>,
    /// Breaks up a Glow with soft noise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere: Option<bool>,
    /// How much the noise changes a Glow, from -5 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_strength: Option<f64>,
    /// How much fine noise a Glow has, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_detail: Option<f64>,
    /// The size of a Glow's noise, from 0.01 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_scale: Option<f64>,
    /// Multiplies the size of a Glow's noise across by 1 + this and down by
    /// 1 − this, from -0.99 to 0.99.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_ratio: Option<f64>,
    /// Another pattern of a Glow's noise, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_evolution: Option<f64>,
    /// How fast a Glow's noise changes from frame to frame, from 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_seethe: Option<f64>,
    /// A Glow's Follow FX Tracker. It does not change the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_tracked: Option<bool>,
    /// What a Glow's blur takes from beyond the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<GlowFraming>,
    /// How a Glow goes over the picture, or how a Vignette's color mixes
    /// with the picture in `advanced`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_type: Option<BlendMode>,
    /// How much of a Glow's composite shows, how much of a Film Grain
    /// shows, or how much of a shading element of a `text_plus` shows, from
    /// 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// A Glow on the picture's negative, which gives the negative of the
    /// result. On a mask node, the mask is the part outside its shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    /// Takes a Glow away where the picture shines, from 0 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<f64>,
    /// Gives a Film Grain the values of a film stock: `texture`, `grain_size`,
    /// `grain_strength`, `offset`, `symmetry` and `softness`, with
    /// `saturation` 0. The other values stay. The other values of this change
    /// go on top. A later change of one of these values makes it `custom`.
    /// `custom` changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<GrainPreset>,
    /// How a Film Grain goes over the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_composite: Option<GrainComposite>,
    /// Shows a Film Grain alone, with the picture's alpha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_only: Option<bool>,
    /// The grain of the clip's first frame on each frame. With Freeze
    /// keyframes, a change puts a keyframe of 0 or 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<bool>,
    /// The pattern of a Film Grain, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<f64>,
    /// How large a Film Grain is, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<f64>,
    /// The width of a Film Grain over its height, from 0.2 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_aspect: Option<f64>,
    /// How strong a Film Grain is, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_strength: Option<f64>,
    /// The code value of a Film Grain with `grain_only`, from 0 to 1. How
    /// far the gradient of a `background` moves along its line, as a part
    /// of its length, from -1000000 to 1000000. How far the levels of the
    /// gradient of a `fast_noise` move, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// Moves a Film Grain to the dark side, under 0.5, or to the bright side,
    /// from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<f64>,
    /// How soft a Film Grain is, or how soft the edge of a Vignette's shape
    /// is, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// Blurs the picture under a Film Grain, from 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_loss: Option<f64>,
    /// Multiplies a Film Grain on red, green and blue, `[r, g, b]`, each from
    /// -10 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_gains: Option<Vec<f64>>,
    /// How much of a Film Grain the dark parts of the picture take, from 0
    /// to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<f64>,
    /// How much of a Film Grain the middle tones of the picture take, from 0
    /// to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtones: Option<f64>,
    /// How much of a Film Grain the bright parts of the picture take, from 0
    /// to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlights: Option<f64>,
    /// On, another pattern of a Film Grain with the same look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animate: Option<bool>,
    /// `basic` is a Vignette's oval in the middle, with its color in the
    /// `normal` mode. `advanced` uses all its values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_mode: Option<VignetteMode>,
    /// The shape of a Vignette, in `advanced`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_shape: Option<VignetteShape>,
    /// How large a Vignette's shape is, from 0.01 to 2. How much a `blur`
    /// node blurs, how large a polygon mask is, the size of the foreground
    /// of a merge, or the size of the text of a `text_plus`, from 0 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Turns a Vignette's shape counter-clockwise, in `advanced`, in degrees
    /// from -360 to 360. Turns a `mandelbrot` counterclockwise, in degrees
    /// from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// How much wider than high a Vignette's shape is, from 0.2 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anamorphism: Option<f64>,
    /// The middle of a Vignette's shape, in `advanced`, `[x, y]` as fractions
    /// of the picture from its bottom left, each from 0 to 1.
    /// The middle of a mask node, where a merge puts the middle of its
    /// foreground, the same way, each from -10 to 10. Where a `text_plus`
    /// puts its text, each from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<Vec<f64>>,
    /// How much of the picture shows through a Vignette's color, in
    /// `advanced`, from 0 (none) to 1 (all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparency: Option<f64>,
    /// The color around a Vignette's shape, `[r, g, b]` in code values. The
    /// color of a shading element of a `text_plus`, `[r, g, b]`, each from
    /// -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec<f64>>,
    /// How strong a Sharpen's detail of the brightness is, from 1 (no change)
    /// to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_amount: Option<f64>,
    /// How large each band of a Sharpen's detail is, from 0.01 to 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_detail_size: Option<f64>,
    /// Multiplies the strength of a Sharpen's fine band, from 1 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_details: Option<f64>,
    /// Multiplies the strength of a Sharpen's medium band, from 1 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium_details: Option<f64>,
    /// Multiplies the strength of a Sharpen's large band, from 1 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_details: Option<f64>,
    /// How strong a Sharpen's detail of the colors is, from 1 to 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_chroma: Option<f64>,
    /// The primaries of the picture that comes in to a Color Space
    /// Transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_color_space: Option<TransformSpace>,
    /// The curve of the picture that comes in to a Color Space Transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_gamma: Option<TransformGamma>,
    /// The primaries of the picture that goes out of a Color Space
    /// Transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_color_space: Option<TransformSpace>,
    /// The curve of the picture that goes out of a Color Space Transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_gamma: Option<TransformGamma>,
    /// How a Color Space Transform fits the light into the range of its
    /// output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_mapping: Option<TransformToneMapping>,
    /// Whether `max_input` sets the input peak luminance of a Color Space
    /// Transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_input: Option<bool>,
    /// The input peak luminance of a Color Space Transform in nits, from 48 to
    /// 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input: Option<f64>,
    /// Whether `max_output` sets the top of a Color Space Transform's
    /// output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_output: Option<bool>,
    /// The top of a Color Space Transform's output in nits, from 48 to
    /// 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<f64>,
    /// The mid-tone anchor of a Color Space Transform in nits, from 0.01 to
    /// 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptation: Option<f64>,
    /// The luminance in nits where `saturation_preserving` begins to lower
    /// saturation, from 1 to 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_start: Option<f64>,
    /// The luminance in nits where `saturation_preserving` reaches neutral
    /// gray, from 500 to 20000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_limit: Option<f64>,
    /// What a Color Space Transform does to colors outside the output gamut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamut_mapping: Option<TransformGamutMapping>,
    /// The saturation level where `saturation_compression` begins to compress,
    /// from 0.5 to 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_knee: Option<f64>,
    /// The top compressed saturation of `saturation_compression`, from 0.5 to
    /// 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_max: Option<f64>,
    /// Whether a Color Space Transform applies the OOTF of its output gamma.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_ootf: Option<bool>,
    /// Whether a Color Space Transform applies the inverse OOTF of its input
    /// gamma.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_ootf: Option<bool>,
    /// Whether a Color Space Transform changes the white of its input to
    /// that of its output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_point_adaptation: Option<bool>,
    /// Whether 1.0 in the linear light of a Color Space Transform's ST2084
    /// and HLG gammas is 203 nits, not 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffuse_white_203: Option<bool>,
    /// Whether a Color Space Transform uses the standard HDR conversion.
    /// Off, an OOTF of an HLG gamma is the HLG OOTF, and the inverse OOTF
    /// does nothing while the forward OOTF is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr_standard_conversion: Option<bool>,
}

/// A change to a `PathFollow`: each value given replaces its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathFollowSet {
    /// Off, the follow stays and does nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The clip whose tracker holds the path (`c1`, or `V1@2s`). On an effect
    /// mask or clip grade window, left out means the clip itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipRef>,
    /// The name of the Tracker node in that clip's composition. Left out, the
    /// clip's first Tracker node is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The number of the pattern in the tracker, from 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// Follow the center of the path across and down. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<bool>,
    /// Follow the change of size of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<bool>,
    /// Follow the change of rotation of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<bool>,
    /// Move from the path's position on `reference` instead of pinning the
    /// middle to the path. Usual: off on a clip, title or effect mask; on on a
    /// grade window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<bool>,
    /// Shift from the followed position, `[x, y]` as fractions of the timeline
    /// frame, Y down. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Timeline time where `scale`, `rotation` and `relative` position match
    /// the follower's own values; null resets it to automatic.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub reference: Option<Option<TimeSpec>>,
}

/// A change to an `EffectMask`: each value given replaces its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectMaskSet {
    /// Off, the mask stays on the effect and does nothing. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// `polygon`, `ellipse` or `rectangle`. Usual: `polygon`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<EffectMaskShape>,
    /// Center of the mask in timeline fractions from top left, Y down.
    /// Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// Width and height of an `ellipse` or `rectangle` mask as fractions of
    /// the timeline frame. Usual: `[0.25, 0.25]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// Vertices of a `polygon` mask relative to `center`, in timeline frame
    /// fractions, Y down (3 to 128 points).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
    /// Counterclockwise rotation in degrees. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// Softness of the mask edge as a fraction of frame width, from 0 to 0.5.
    /// Usual: 0.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<f64>,
    /// Apply the effect outside the mask instead of inside. Usual: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    /// Follow a tracked motion path on this clip or another clip; null takes
    /// it off.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub follow: Option<Option<Box<PathFollowSet>>>,
}

/// A change to a clip's Dynamic Zoom: each field given replaces its own,
/// and the rest stay as they are. A clip without one starts from a start
/// box 0.8 of the picture and an end box all of it, both in the middle,
/// `linear`: a pull out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DynamicZoomSet {
    /// The box on the clip's first frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<ZoomBoxSet>,
    /// The box a frame after its last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<ZoomBoxSet>,
    /// How it goes from one to the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

/// A change to a box of a Dynamic Zoom, which has the picture's shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoomBoxSet {
    /// Its middle, `[x, y]` as fractions of the picture from its top left,
    /// as it shows after the flips, each from -100 to 100: `[0.5, 0.5]` is
    /// the picture's middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// Its width and height as a fraction of the picture's, from 1/100 to
    /// 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
}

impl ZoomBoxSet {
    fn on(&self, b: ZoomBox) -> ZoomBox {
        ZoomBox {
            center: self.center.unwrap_or(b.center),
            size: self.size.unwrap_or(b.size),
        }
    }
}

/// A change to the stabilization of a clip: each field given replaces its
/// own, and the rest stay as they are. A change of `mode`, `camera_lock`,
/// `zoom`, `cropping_ratio`, `smooth` or `strength` changes the picture
/// only when `picture.stabilize` runs again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StabilizationSet {
    /// The motion that the analysis finds and takes out: `perspective`,
    /// `similarity` or `translation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<StabilizeMode>,
    /// On, the picture holds the view of the first frame. The cropping
    /// ratio, the smoothing and the strength do nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_lock: Option<bool>,
    /// On, the picture is zoomed so that no edge shows in the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<bool>,
    /// The share of the width and the height of the picture that stays in
    /// the frame at the most, from 0.25 to 1. At 1 there is no correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cropping_ratio: Option<f64>,
    /// How smooth the camera path becomes, from 0.25 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    /// How much of the correction the picture gets, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// False turns the correction off: it stays and does nothing. True
    /// turns it on again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

impl StabilizationSet {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn on(&self, s: &Stabilization) -> Stabilization {
        let v = s.values;
        Stabilization {
            values: Stabilizing {
                mode: self.mode.unwrap_or(v.mode),
                camera_lock: self.camera_lock.unwrap_or(v.camera_lock),
                zoom: self.zoom.unwrap_or(v.zoom),
                cropping_ratio: self.cropping_ratio.or(v.cropping_ratio),
                smooth: self.smooth.or(v.smooth),
                strength: self.strength.or(v.strength),
            },
            off: self.on.map_or(s.off, |on| !on),
            made: s.made.clone(),
        }
    }
}

impl DynamicZoomSet {
    pub fn on(&self, z: DynamicZoom) -> DynamicZoom {
        DynamicZoom {
            start: self.start.map_or(z.start, |b| b.on(z.start)),
            end: self.end.map_or(z.end, |b| b.on(z.end)),
            ease: self.ease.unwrap_or(z.ease),
        }
    }
}

/// A change to a track's ducking: each field given replaces its own, and
/// the rest stay as they are. A new one is on, at the usual values: Duck
/// Amount 2.7 dB, Lookahead 15 ms, Rise Time 10 ms, Hold 150 ms, Recovery
/// Time 750 ms, by speech, and from -40.5 dBFS by level. Its source is the
/// other audio track when there is only one; else it has none. A value past
/// an end of its range is set to that end.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuckSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The audio tracks whose sound dips it (`A2`), never its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<String>>,
    /// True: its sources are every other audio track. Not with `sources`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_other_tracks: bool,
    /// The Duck Amount: how far it dips, in dB, from 0 to 18.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_db: Option<f64>,
    /// How long before a source starts the full dip is reached, in ms,
    /// from 0 to 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead_ms: Option<f64>,
    /// The Rise Time: how long the gain takes to fall to the full dip, in
    /// ms, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_ms: Option<f64>,
    /// How long the full dip stays after a source stops, in ms, from 0 to
    /// 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// The Recovery Time: how long the gain takes to come back after the
    /// hold, in ms, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_ms: Option<f64>,
    /// What makes a source active: `speech`, or `level`, its sound at or
    /// above `threshold_db`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect: Option<DuckDetect>,
    /// With `level`: the peak in dBFS, after the source's clip gain and
    /// fader, from which it is active, from -96 to 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
}

/// A change to the Dialogue Leveler of a clip or a track: each field given
/// replaces its own, and the rest stay as they are. A clip or a track has
/// none until it gets a change.
/// With `on` true, a new one has the preset `allow_wider_dynamics`, its three
/// processes on and an output gain of 2, as the Inspector's switch gives.
/// Else a new one has that preset, its three processes off and an output
/// gain of 0, and it is on unless `on` is false.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueLevelerSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// How far each of the three processes goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<crate::model::LevelerPreset>,
    /// Rides loud dialogue down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_loud: Option<bool>,
    /// Lifts soft dialogue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift_soft: Option<bool>,
    /// Lowers the sound between the lines of dialogue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_reduction: Option<bool>,
    /// The output gain in dB, from 0 to 6. Only with `reduce_loud` on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_gain_db: Option<f64>,
}

/// A change to a compressor: each field given replaces its own, and the
/// rest stay as they are. A new one has Threshold -15 dB, Ratio 2, Knee 0,
/// Mix 0, Attack 1.4 ms, Hold 0 and Release 93 ms. A clip's new one is on,
/// with Makeup Gain 0. A track's new one is off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompressorSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The level above which it compresses, in dB, from -50 to 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
    /// The ratio of the input to the output, from 1.2 to 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// How soft the curve is around the threshold, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knee: Option<f64>,
    /// The share of the input in the result, from 0 to 100: 0 is all
    /// compressed sound, and 100 is the input alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<f64>,
    /// How fast it starts to compress, in ms, from 0.7 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_ms: Option<f64>,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// How fast it stops to compress, in ms, from 50 to 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_ms: Option<f64>,
    /// A clip's gain of the compressed sound before the mix, in dB, from 0
    /// to 24. A track's compressor
    /// takes none: the Dynamics have `makeup_db`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub makeup_db: Option<f64>,
}

/// A change to a track's Dynamics: each field given replaces its own, and
/// the rest stay as they are. New ones are on, with each module off and
/// Make Up 0 dB.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackDynamicsSet {
    /// A named preset, applied before the other fields given. It sets every
    /// value but the Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<crate::model::DynamicsPreset>,
    /// The switch. Off keeps the settings, and the sound plays without
    /// them. On brings them back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The Expander or Gate, the first module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expander: Option<ExpanderSet>,
    /// The Compressor, after the Expander or Gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<CompressorSet>,
    /// The Limiter, after the Compressor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiter: Option<LimiterSet>,
    /// The gain after the modules, in dB, from 0 to 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub makeup_db: Option<f64>,
    /// The Sidechain of the Compressor: each field given replaces its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<SidechainSet>,
}

/// A change to the Sidechain of a track's Compressor.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SidechainSet {
    /// On: the Compressor reads the source. On needs a source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The audio track that the Compressor reads (`A2`), never its own.
    /// null sets none, and turns the Sidechain off.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub source: Option<Option<String>>,
}

/// A change to an Expander or Gate: each field given replaces its own. A
/// new one is an expander, off, with Threshold -35 dB, Range 18 dB, Ratio
/// 1.1, Attack 1.4 ms, Hold 0 and Release 93 ms.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpanderSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// A gate: it lowers the level by 4 dB for each dB below the threshold.
    /// False, an expander: by its ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<bool>,
    /// The level below which it lowers the level, in dB, from -50 to 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
    /// The most that it lowers the level, in dB, from 0 to 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_db: Option<f64>,
    /// The expander's change of the output for each dB of the input below
    /// the threshold, in dB, from 1.1 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// How fast it opens, in ms, from 0.5 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_ms: Option<f64>,
    /// How long it stays open after the level falls, in ms, from 0 to 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// How fast it closes, in ms, from 50 to 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_ms: Option<f64>,
}

/// A change to a Limiter: each field given replaces its own. A new one is
/// off, with Threshold -21 dB, Attack 0.71 ms, Hold 0 and Release 93 ms.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LimiterSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The level above which it limits, in dB, from -30 to 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
    /// How fast it starts to limit, in ms, from 0.7 to 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_ms: Option<f64>,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// How fast it stops to limit, in ms, from 50 to 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_ms: Option<f64>,
}

/// A change to a clip's Noise Reduction: each field given replaces its own,
/// and the rest stay as they are. A new one is on: Threshold 12 dB, Attack
/// 200 ms, Sensitivity 3 dB, Ratio 4, Frequency Smoothing 25, Time Smoothing
/// on, Dry/Wet 100 and Level 0.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoiseReductionSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// How far above the noise a sound must be to stay, in dB, from 0 to
    /// 40. A higher value removes more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
    /// How fast the noise profile follows a change, in ms, from 10 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_ms: Option<f64>,
    /// How much the noise profile is raised, in dB, from 0 to 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity_db: Option<f64>,
    /// How much faster the signal profile is than the noise profile, from
    /// 1 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// How much the result is smoothed across frequencies, in percent,
    /// from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_smoothing: Option<f64>,
    /// Smooths the result over time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_smoothing: Option<bool>,
    /// The share of the processed sound, in percent, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_wet: Option<f64>,
    /// The gain before the mix with the dry sound, in dB, from -6 to 18.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_db: Option<f64>,
}

/// A change to a clip's Reverb: each field given replaces its own, and the
/// rest stay as they are. A new one is on: a room of 4 m by 20.11 m by
/// 12.43 m, Pre-Delay 0 ms, Reverb Time 950 ms, Distance 4 m, Brightness
/// 50, Modulation 2, low shelves at 300 Hz and high shelves at 10000 Hz
/// with 0 dB, Dry/Wet 100, and the three levels at 0 dB.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReverbSet {
    /// On or off. Off keeps the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The height of the room in m, from 2 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_height_m: Option<f64>,
    /// The length of the room in m, from 3 to 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_length_m: Option<f64>,
    /// The width of the room in m, from 4 to 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_width_m: Option<f64>,
    /// The time added before the reflections and the reverberation, in
    /// ms, from -200 to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_delay_ms: Option<f64>,
    /// The decay time of the late reverberation, in ms, from 100 to 4000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_time_ms: Option<f64>,
    /// The distance from the source to the listener, in m, from 0.01 to
    /// 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    /// How the decay time changes with the frequency, from 6 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    /// From 0 to 100. It does not change the sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulation: Option<f64>,
    /// The low shelf of the early reflections, in Hz, from 150 to 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub early_low_freq_hz: Option<f64>,
    /// The high shelf of the early reflections, in Hz, from 1000 to 16000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub early_high_freq_hz: Option<f64>,
    /// The gain of the low shelf of the early reflections, in dB, from -18
    /// to 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub early_low_gain_db: Option<f64>,
    /// The gain of the high shelf of the early reflections, in dB, from -18
    /// to 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub early_high_gain_db: Option<f64>,
    /// The low shelf of the late reverberation, in Hz, from 150 to 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_low_freq_hz: Option<f64>,
    /// The high shelf of the late reverberation, in Hz, from 1000 to 16000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_high_freq_hz: Option<f64>,
    /// The gain of the low shelf of the late reverberation, in dB, from -18
    /// to 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_low_gain_db: Option<f64>,
    /// The gain of the high shelf of the late reverberation, in dB, from
    /// -18 to 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_high_gain_db: Option<f64>,
    /// The share of the processed sound, in percent, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_wet: Option<f64>,
    /// The level of the direct sound, in dB, from -42.4 (off) to 6.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_db: Option<f64>,
    /// The level of the early reflections, in dB, from -42.4 (off) to 6.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub early_db: Option<f64>,
    /// The level of the late reverberation, in dB, from -42.4 (off) to 6.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_db: Option<f64>,
}

/// A change to an audio plugin on a clip or a track insert.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioPluginSet {
    /// Switch of the plugin. Off keeps its parameters and state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Catalog id or name of the plugin when replacing an insert with
    /// `effect: plugin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Format (`vst3`, `au` or `clap`) when replacing an insert by id
    /// without a catalog match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<crate::model::PluginFormat>,
    /// Display name of the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Parameter values to update, keyed by parameter id. VST3 uses
    /// normalized `0..1` values; Audio Units and CLAP use `min..max`.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        with = "crate::model::u32_map"
    )]
    #[schemars(with = "BTreeMap<u32, f64>")]
    pub params: BTreeMap<u32, f64>,
    /// Reset parameters and clear saved binary state before applying other
    /// fields.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
    /// Base64-encoded binary plugin state. An empty string clears saved
    /// state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

/// A change to a clip's equalizer: each field given replaces its own, and
/// the rest stay as they are. A new one is flat, and on unless `on` is
/// false. Band 1 is a `hi_pass` at 97 Hz and band 6 a `lo_pass` at
/// 19000 Hz, both off. Band 2 is a `lo_shelf` at 117 Hz, bands 3 and 4 are
/// `bell` filters at 239 and 1200 Hz, and band 5 is a `hi_shelf` at
/// 6000 Hz.
/// A fade of a clip's sound: each field given replaces its own. A new fade
/// needs `frames`, and its curve starts as a straight line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SoundFadeSet {
    /// The length in frames from the edge of the clip, more than 0.
    #[serde(default)]
    pub frames: Option<f64>,
    /// X-Level, from -120 to -10. -60 at an X-Point of 50 is a straight
    /// line.
    #[serde(default)]
    pub x_level: Option<f64>,
    /// X-Point, in percent of the fade from its left end, from 1 to 99.
    #[serde(default)]
    pub x_point: Option<f64>,
}

/// Which end of a clip's sound fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FadeEnd {
    /// The fade in at the start.
    In,
    /// The fade out at the end.
    Out,
}

/// The Fade In or Fade Out of Batch Fades.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchFade {
    /// The length in frames, 1 or more.
    pub frames: i64,
    /// The curve: X-Level and X-Point as in `clip.set`. Left out, a
    /// straight line.
    #[serde(default)]
    pub x_level: Option<f64>,
    #[serde(default)]
    pub x_point: Option<f64>,
    /// Replace a fade that a clip has. Without it, that fade stays.
    #[serde(default)]
    pub overwrite: bool,
}

/// The Crossfade of Batch Fades.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchCrossFade {
    /// The length in frames, 1 or more, centered on the edit.
    pub frames: i64,
    /// `equal_power` keeps the power of the sound (a Cross Fade +3 dB).
    /// `equal_gain` keeps its gain (a Cross Fade 0 dB).
    #[serde(default)]
    pub kind: CrossFadeKind,
    /// Replace a transition that an edit has. Without it, that transition
    /// stays.
    #[serde(default)]
    pub overwrite: bool,
}

/// How a cross fade of Batch Fades keeps the level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossFadeKind {
    #[default]
    EqualPower,
    EqualGain,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EqualizerSet {
    /// The switch. Off keeps the bands, and the sound plays without them.
    /// On brings them back. The first time on, bands 2 to 5 are on and
    /// bands 1 and 6 are off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The bands to change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<EqBandSet>,
}

/// A change to one band of an equalizer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EqBandSet {
    /// The band, from 1 to 6.
    pub band: u32,
    /// On or off. Off keeps its values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Its filter. On a clip, band 1 has `lo_shelf`, `bell`, `notch`,
    /// `hi_shelf` and `hi_pass`, and band 6 has `lo_pass`, `lo_shelf`,
    /// `bell`, `notch` and `hi_shelf`. On a track, band 1 has `lo_shelf`,
    /// `bell`, `hi_shelf` and `hi_pass`, and band 6 has `lo_pass`,
    /// `lo_shelf`, `bell` and `hi_shelf`. Bands 2 to 5 have `lo_shelf`,
    /// `bell`, `notch` and `hi_shelf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::model::EqKind>,
    /// Its frequency in Hz, from 20 to 22000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq: Option<f64>,
    /// Its gain in dB: on a clip from -70 to 24, on a track from -20 to
    /// 20. Only `bell`, `lo_shelf` and `hi_shelf` use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f64>,
    /// Its width: on a clip from 0.3 to 100, on a track from 0.3 to 10.3.
    /// A track keeps the Q of its step of 1/15: 0.55 becomes 8/15.
    /// `bell` uses it, and on a track of the `fire` type the shelves too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<f64>,
}

/// A change to a track's equalizer: each field given replaces its own, and
/// the rest stay as they are. A new one is flat, of the `fire` type, and
/// on unless `on` is false. Band 1 is a `hi_pass` at 70 Hz and band 6 a
/// `lo_pass` at 22000 Hz, both off, with slopes of 12 dB per octave. Band 2
/// is a `lo_shelf` at 118 Hz, bands 3 and 4 are `bell` filters at 240 and
/// 1223 Hz with Q 16/15, and band 5 is a `hi_shelf` at 6048 Hz. The shelves
/// have Q 7/3.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackEqualizerSet {
    /// A named preset, applied before the other fields given. It sets the
    /// type `earth`, the switch on, the Gain and every band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<crate::model::EqPreset>,
    /// The switch. Off keeps the bands, and the sound plays without them.
    /// On brings them back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The response curve of all the bands: `earth`, `air`, `ice` or
    /// `fire`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<crate::model::EqType>,
    /// The bands to change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<EqBandSet>,
    /// The slope of band 1 as a `hi_pass` filter, in dB per octave: 6,
    /// 12, 18 or 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hi_pass_slope: Option<u32>,
    /// The slope of band 6 as a `lo_pass` filter, in dB per octave: 6,
    /// 12, 18 or 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lo_pass_slope: Option<u32>,
    /// The Gain after the bands, in dB, from -20 to 20. A value past an
    /// end goes to that end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f64>,
}

fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// What Delete Render Cache deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CacheDelete {
    /// Every file of the render cache.
    All,
    /// The files without a frame of this timeline.
    Unused,
    /// The files with frames where the given clips show.
    Clips,
}

/// One value or a list (`"c1"` or `["c1", "c2"]`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for OneOrMany<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Array(items) => items
                .into_iter()
                .map(|v| T::deserialize(v).map_err(D::Error::custom))
                .collect::<Result<_, _>>()
                .map(Self::Many),
            v => T::deserialize(v).map(Self::One).map_err(D::Error::custom),
        }
    }
}

impl<T: Clone> OneOrMany<T> {
    pub fn to_vec(&self) -> Vec<T> {
        match self {
            Self::One(v) => vec![v.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

impl<T> OneOrMany<T> {
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        match self {
            Self::One(v) => std::slice::from_mut(v).iter_mut(),
            Self::Many(v) => v.iter_mut(),
        }
    }
}

pub fn protocol_schema() -> &'static serde_json::Value {
    static SCHEMA: OnceLock<serde_json::Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        std::thread::Builder::new()
            .name("vidcut-schema".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                serde_json::to_value(schemars::schema_for!(Request)).expect("protocol schema")
            })
            .expect("schema thread")
            .join()
            .expect("schema thread join")
    })
}

pub fn method_names(variant: &serde_json::Value) -> Vec<&str> {
    let method = &variant["properties"]["method"];
    match method.get("const").and_then(serde_json::Value::as_str) {
        Some(name) => vec![name],
        None => method
            .get("enum")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect(),
    }
}

pub fn resolve_ref<'a>(
    schema: &'a serde_json::Value,
    defs: &'a serde_json::Map<String, serde_json::Value>,
) -> &'a serde_json::Value {
    static NULL: serde_json::Value = serde_json::Value::Null;
    let mut schema = schema;
    for _ in 0..8 {
        match schema
            .get("$ref")
            .and_then(serde_json::Value::as_str)
            .and_then(|r| r.strip_prefix("#/$defs/"))
        {
            Some(name) => schema = defs.get(name).unwrap_or(&NULL),
            None => break,
        }
    }
    schema
}

fn method_params() -> &'static HashMap<String, HashSet<String>> {
    static PARAMS: OnceLock<HashMap<String, HashSet<String>>> = OnceLock::new();
    PARAMS.get_or_init(|| {
        let root = protocol_schema();
        let empty = serde_json::Map::new();
        let defs = root["$defs"].as_object().unwrap_or(&empty);
        let mut out = HashMap::new();
        for variant in root["oneOf"].as_array().into_iter().flatten() {
            let mut names = HashSet::new();
            if let Some(params) = variant.pointer("/properties/params") {
                parameter_names(params, defs, &mut names, 0);
            }
            for method in method_names(variant) {
                out.insert(method.to_string(), names.clone());
            }
        }
        out
    })
}

fn parameter_names(
    schema: &serde_json::Value,
    defs: &serde_json::Map<String, serde_json::Value>,
    out: &mut HashSet<String>,
    depth: u8,
) {
    if depth == 8 {
        return;
    }
    let schema = resolve_ref(schema, defs);
    if let Some(props) = schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
    {
        out.extend(props.keys().cloned());
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        let Some(items) = schema.get(key).and_then(serde_json::Value::as_array) else {
            continue;
        };
        for item in items {
            parameter_names(item, defs, out, depth + 1);
        }
    }
}

#[derive(Deserialize)]
struct Batch {
    commands: Vec<serde_json::Value>,
    label: Option<String>,
}

fn batch(params: serde_json::Value) -> Result<Request, String> {
    let Batch { commands, label } =
        serde_json::from_value(params).map_err(|e| format!("invalid params for apply: {e}"))?;
    let commands = commands
        .into_iter()
        .enumerate()
        .map(|(i, command)| batched(command).map_err(|e| format!("entry {}: {e}", i + 1)))
        .collect::<Result<_, _>>()?;
    Ok(Request::Apply { commands, label })
}

fn batched(command: serde_json::Value) -> Result<Request, String> {
    let envelope = Envelope::from_json(command)?;
    if envelope.if_rev.is_some() || envelope.dry_run {
        return Err("put dry_run and if_rev on apply, not on its commands".into());
    }
    Ok(envelope.request)
}

impl Request {
    pub fn method(&self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(m)) => m
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        }
    }

    pub fn from_parts(method: &str, params: Option<serde_json::Value>) -> Result<Self, String> {
        let Some(known) = method_params().get(method) else {
            return Err(format!("unknown method {method:?}; see `vidcut schema`"));
        };
        let params = match params {
            None | Some(serde_json::Value::Null) => serde_json::json!({}),
            Some(params) => params,
        };
        if let Some(given) = params.as_object() {
            let unknown: Vec<&str> = given
                .iter()
                .filter(|(key, value)| !value.is_null() && !known.contains(key.as_str()))
                .map(|(key, _)| key.as_str())
                .collect();
            if !unknown.is_empty() {
                return Err(format!(
                    "unknown parameter(s) {} for {method}; see `vidcut schema {method}`",
                    unknown.join(", ")
                ));
            }
        }
        if method == "apply" {
            return batch(params);
        }
        serde_json::from_value(serde_json::json!({ "method": method, "params": params }))
            .map_err(|e| format!("invalid params for {method}: {e}"))
    }

    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::ProjectOpen { .. }
                | Self::ViewerSet { .. }
                | Self::ViewerMarksSet { .. }
                | Self::ViewerMarksClear {}
                | Self::ViewerFrame { .. }
                | Self::ViewerLoad { .. }
                | Self::ViewerMatchFrame { .. }
                | Self::PlayerPlay { .. }
                | Self::PlayerPause { .. }
                | Self::PlayerToggle { .. }
                | Self::PlayerSeek { .. }
                | Self::PlayerStep { .. }
                | Self::PlayerState {}
                | Self::PlayerMute { .. }
                | Self::PlayerStats { .. }
                | Self::PlayerAudioScrubbing { .. }
                | Self::PlayerLoop { .. }
                | Self::PlayerBounds { .. }
                | Self::PlayerFastReview { .. }
                | Self::MixerPreview { .. }
                | Self::LoudnessGet {}
                | Self::LoudnessSet { .. }
                | Self::LoudnessReset {}
                | Self::PoolSet { .. }
                | Self::SelectionGet {}
                | Self::SelectionSet { .. }
                | Self::GuiScreenshot { .. }
                | Self::GuiLog { .. }
                | Self::GuiWindow { .. }
                | Self::GuiQuit {}
                | Self::GuiShow { .. }
                | Self::GuiClose { .. }
                | Self::GuiViewerOverlay { .. }
                | Self::GuiPage { .. }
                | Self::GuiNodes { .. }
                | Self::GuiGradeNodes { .. }
                | Self::GuiNodeView { .. }
                | Self::GuiGallery { .. }
                | Self::GuiWipe { .. }
                | Self::GuiSplitScreen { .. }
                | Self::GuiViewers { .. }
                | Self::GuiPageTime { .. }
                | Self::GuiState {}
                | Self::GuiOnly { .. }
                | Self::GuiAutomation { .. }
                | Self::GuiElasticView { .. }
                | Self::GuiSourceTracks { .. }
                | Self::GuiTarget { .. }
                | Self::GuiTimeline(_)
                | Self::GuiAudioZoom { .. }
                | Self::GuiWorkspace { .. }
                | Self::GuiTrimEditor { .. }
                | Self::GuiDynamicTrim { .. }
                | Self::GuiEditTool { .. }
                | Self::JobsList {}
                | Self::JobsGet { .. }
                | Self::JobsCancel { .. }
                | Self::JobsWait { .. }
                | Self::CacheStatus {}
                | Self::CacheDelete { .. }
        )
    }

    pub fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::Schema { .. }
                | Self::Doctor {}
                | Self::Reset { .. }
                | Self::Probe { .. }
                | Self::ProjectCreate { .. }
                | Self::PresetsList {}
                | Self::PresetsGet { .. }
                | Self::PresetsSave { .. }
                | Self::PresetsDelete { .. }
                | Self::LooksList { .. }
                | Self::LooksSave { .. }
                | Self::LooksDelete { .. }
                | Self::LutsList {}
                | Self::PluginsList { .. }
                | Self::PluginsParams { .. }
                | Self::PluginsRescan { .. }
                | Self::EncodersList { .. }
                | Self::DecodersList {}
                | Self::ModelsList {}
                | Self::ModelsCheck { .. }
                | Self::PreferencesGet {}
                | Self::PreferencesSet(_)
                | Self::PreferencesReset {}
                | Self::ViewerGuides { .. }
                | Self::ViewerScopes { .. }
                | Self::KeysList { .. }
                | Self::KeysSet { .. }
                | Self::KeysReset { .. }
                | Self::KeysSets {}
                | Self::KeysUse { .. }
                | Self::KeysSave { .. }
                | Self::KeysDelete { .. }
                | Self::KeysExport { .. }
                | Self::KeysImport { .. }
                | Self::IndexLayoutsList {}
                | Self::IndexLayoutsSave { .. }
                | Self::IndexLayoutsUse { .. }
                | Self::IndexLayoutsDelete { .. }
                | Self::ServicesSetKey { .. }
                | Self::ServicesRemoveKey { .. }
                | Self::CacheList {}
                | Self::CacheClear { .. }
                | Self::VoicesList {}
                | Self::VoicesRename { .. }
                | Self::VoicesRemove { .. }
        )
    }

    pub fn in_queue(&self) -> bool {
        matches!(
            self,
            Self::RenderAdd(_)
                | Self::RenderUpdate { .. }
                | Self::RenderRemove { .. }
                | Self::RenderMove { .. }
                | Self::RenderRename { .. }
                | Self::RenderClear { .. }
                | Self::RenderClearStatus { .. }
                | Self::RenderEnded { .. }
        )
    }

    pub fn is_mutation(&self) -> bool {
        !self.is_live()
            && !matches!(
                self,
                Self::ProjectGet {}
                    | Self::SpeakersList {}
                    | Self::ProjectSummary {}
                    | Self::ProjectCreate { .. }
                    | Self::TrackList {}
                    | Self::BusList {}
                    | Self::VcaList {}
                    | Self::AutomationList { .. }
                    | Self::AutomationCopy { .. }
                    | Self::BinsList {}
                    | Self::MarksGet { .. }
                    | Self::KeyframesList { .. }
                    | Self::KeyframesCopy { .. }
                    | Self::GradeCopy { .. }
                    | Self::GradeWindowCopy { .. }
                    | Self::GalleryGet {}
                    | Self::GalleryAlbumList {}
                    | Self::ColorGroupGet {}
                    | Self::GalleryMemoryList {}
                    | Self::MarkersList { .. }
                    | Self::MarkersExport { .. }
                    | Self::TimelineIndex { .. }
                    | Self::IndexLayoutsList {}
                    | Self::IndexLayoutsSave { .. }
                    | Self::IndexLayoutsUse { .. }
                    | Self::IndexLayoutsDelete { .. }
                    | Self::SubtitlesList { .. }
                    | Self::TitlesList { .. }
                    | Self::GeneratorsList { .. }
                    | Self::PictureGet { .. }
                    | Self::RawGet { .. }
                    | Self::GradeGet { .. }
                    | Self::MotionList { .. }
                    | Self::SubtitlesExport { .. }
                    | Self::AnalyzeWords { .. }
                    | Self::MediaTranscribe {
                        speakers: false,
                        ..
                    }
                    | Self::MediaTranscriptsList { .. }
                    | Self::MediaTranscriptsRemove { .. }
                    | Self::MediaList {}
                    | Self::MediaGet { .. }
                    | Self::MediaDetails { .. }
                    | Self::MulticamLayout { .. }
                    | Self::MulticamList {}
                    | Self::MulticamRows { .. }
                    | Self::Probe { .. }
                    | Self::TimelineGet { .. }
                    | Self::TimelineList {}
                    | Self::TimelineAt { .. }
                    | Self::TimelineEditPoints {}
                    | Self::TimelineBoring { .. }
                    | Self::AnalyzeSilence { .. }
                    | Self::AnalyzeScenes { .. }
                    | Self::AnalyzeBlack { .. }
                    | Self::AnalyzeLoudness { .. }
                    | Self::AnalyzeDucking { .. }
                    | Self::StoryboardRender { .. }
                    | Self::HistoryGet { .. }
                    | Self::Schema { .. }
                    | Self::Doctor {}
                    | Self::Reset { .. }
                    | Self::ModelsList {}
                    | Self::ModelsCheck { .. }
                    | Self::ExportPlan(_)
                    | Self::ExportStart(_)
                    | Self::RenderList {}
                    | Self::RenderStart { .. }
                    | Self::FrameRender { .. }
                    | Self::FrameScope { .. }
                    | Self::PresetsList {}
                    | Self::PresetsGet { .. }
                    | Self::PresetsSave { .. }
                    | Self::PresetsDelete { .. }
                    | Self::LooksList { .. }
                    | Self::LooksSave { .. }
                    | Self::LooksDelete { .. }
                    | Self::LutsList {}
                    | Self::PluginsList { .. }
                    | Self::PluginsParams { .. }
                    | Self::PluginsRescan { .. }
                    | Self::EncodersList { .. }
                    | Self::DecodersList {}
                    | Self::PreferencesGet {}
                    | Self::PreferencesSet(_)
                    | Self::PreferencesReset {}
                    | Self::ViewerGuides { .. }
                    | Self::ViewerScopes { .. }
                    | Self::KeysList { .. }
                    | Self::KeysSet { .. }
                    | Self::KeysReset { .. }
                    | Self::KeysSets {}
                    | Self::KeysUse { .. }
                    | Self::KeysSave { .. }
                    | Self::KeysDelete { .. }
                    | Self::KeysExport { .. }
                    | Self::KeysImport { .. }
                    | Self::ServicesSetKey { .. }
                    | Self::ServicesRemoveKey { .. }
                    | Self::EditCopy { .. }
                    | Self::CacheList {}
                    | Self::CacheClear { .. }
                    | Self::VoicesList {}
                    | Self::VoicesSave { .. }
                    | Self::VoicesRename { .. }
                    | Self::VoicesRemove { .. }
            )
    }

    pub fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::MediaAdd { paths, .. } => paths.iter_mut().collect(),
            Self::MediaRelink { path, search, .. } => {
                path.iter_mut().chain(search.iter_mut()).collect()
            }
            Self::MediaAddFolder { path, .. }
            | Self::Probe { path }
            | Self::KeysExport { path, .. }
            | Self::KeysImport { path, .. }
            | Self::SubtitlesExport { out: path, .. } => vec![path],
            Self::SubtitlesImport { path, .. } => path.iter_mut().collect(),
            Self::TimelineIndex { out, .. } => out.iter_mut().collect(),
            Self::MarkersExport { out, .. } => vec![out],
            Self::CacheClear { projects } => projects.iter_mut().collect(),
            Self::SubtitlesTranscribe {
                model_file,
                vad_file,
                ..
            }
            | Self::AnalyzeWords {
                model_file,
                vad_file,
                ..
            }
            | Self::MediaTranscribe {
                model_file,
                vad_file,
                ..
            } => model_file.iter_mut().chain(vad_file.iter_mut()).collect(),
            Self::ProjectOpen { path, save_as, .. } => {
                std::iter::once(path).chain(save_as.iter_mut()).collect()
            }
            Self::ProjectCreate { path, from, .. } => {
                std::iter::once(path).chain(from.iter_mut()).collect()
            }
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
            Self::ExportPlan(p)
            | Self::ExportStart(p)
            | Self::RenderAdd(p)
            | Self::RenderUpdate { export: p, .. } => vec![&mut p.output],
            Self::FrameRender { out, .. }
            | Self::FrameScope { out, .. }
            | Self::StoryboardRender { out, .. }
            | Self::GuiScreenshot { out, .. } => vec![out],
            Self::Apply { commands, .. } => commands.iter_mut().flat_map(Self::paths_mut).collect(),
            Self::MediaSet { input_lut, .. } => input_lut
                .iter_mut()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            Self::ProjectSet(set) => set
                .input_lut
                .iter_mut()
                .chain(set.output_lut.iter_mut())
                .chain(set.video_monitor_lut.iter_mut())
                .chain(set.color_viewer_lut.iter_mut())
                .chain(set.scopes_lut.iter_mut())
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Gui,
    Cli,
    Mcp,
    Ipc,
    File,
    #[serde(other)]
    Other,
}

impl ClientKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gui => "GUI",
            Self::Cli => "CLI",
            Self::Mcp => "MCP",
            Self::Ipc => "IPC",
            Self::File => "File",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Client {
    pub kind: ClientKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Client {
    pub fn new(kind: ClientKind, name: Option<String>) -> Self {
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        Self { kind, name }
    }

    pub fn shown(&self) -> String {
        match &self.name {
            Some(n) => n.clone(),
            None => self.kind.name().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub request: Request,
    pub if_rev: Option<u64>,
    pub dry_run: bool,
    pub client: Option<Client>,
}

impl Envelope {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            if_rev: None,
            dry_run: false,
            client: None,
        }
    }

    pub fn by(mut self, client: Client) -> Self {
        self.client = Some(client);
        self
    }

    pub fn normalized(mut self) -> Self {
        if self.dry_run
            && let Request::ExportStart(params) = self.request
        {
            self.request = Request::ExportPlan(params);
        }
        self
    }

    pub fn check_rev(&self, rev: u64) -> crate::Result<()> {
        match self.if_rev {
            Some(want) if want != rev && !self.request.is_projectless() => {
                Err(crate::Error::conflict(format!(
                    "project is at revision {rev}, not {want}; re-read it and retry"
                )))
            }
            _ => Ok(()),
        }
    }

    pub fn from_json(value: serde_json::Value) -> Result<Self, String> {
        let serde_json::Value::Object(mut obj) = value else {
            return Err("a request must be a JSON object with \"method\"".into());
        };
        let method = obj
            .remove("method")
            .and_then(|m| m.as_str().map(str::to_string))
            .ok_or("missing \"method\"")?;
        let client = match obj.remove("client") {
            Some(v) => Some(
                serde_json::from_value::<Client>(v)
                    .map_err(|e| format!("client: {e}"))
                    .map(|c| Client::new(c.kind, c.name))?,
            ),
            None => None,
        };
        let mut params = obj.remove("params");
        let mut take = |key: &str| -> Option<serde_json::Value> {
            obj.remove(key).or_else(|| {
                params
                    .as_mut()
                    .and_then(|p| p.as_object_mut())
                    .and_then(|p| p.remove(key))
            })
        };
        let if_rev = match take("if_rev") {
            Some(v) => Some(v.as_u64().ok_or("if_rev must be a non-negative integer")?),
            None => None,
        };
        let dry_run = match take("dry_run") {
            Some(v) => v.as_bool().ok_or("dry_run must be a boolean")?,
            None => false,
        };
        Ok(Self {
            request: Request::from_parts(&method, params)?,
            if_rev,
            dry_run,
            client,
        })
    }
}

/// Ids touched by a mutation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

/// The reply to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    /// Project revision after the request (unchanged for queries and dry runs).
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Changes::is_empty")]
    pub changes: Changes,
    /// Method-specific result.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub result: serde_json::Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Where the request ran: `headless` or `gui:<pid>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub via: String,
    /// Problems that did not fail the request. An undo history that could
    /// not be written is one: the edit is saved, and the text says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_method_names_the_method() {
        let e = Request::from_parts("no.such", None).unwrap_err();
        assert_eq!(e, "unknown method \"no.such\"; see `vidcut schema`");
    }

    #[test]
    fn keyframes_parses_as_a_panel() {
        let request = Request::from_parts(
            "gui.show",
            Some(serde_json::json!({ "panel": "keyframes" })),
        )
        .unwrap();
        assert_eq!(
            request,
            Request::GuiShow {
                panel: GuiPanel::Keyframes,
                track: None,
                insert: None,
                clip: None,
                plugin: None,
                native: None,
            }
        );
    }

    #[test]
    fn a_bad_panel_is_invalid_params() {
        let e = Request::from_parts("gui.show", Some(serde_json::json!({ "panel": "log" })))
            .unwrap_err();
        assert!(
            e.starts_with("invalid params for gui.show: unknown variant `log`, expected "),
            "{e}"
        );
    }

    #[test]
    fn every_parameter_given_is_known() {
        use serde_json::json;
        for params in [
            json!({ "auto": false }),
            json!({ "media": null, "width": null, "auto": false }),
            json!({ "media": ["m1"], "auto": true }),
        ] {
            Request::from_parts("proxy.generate", Some(params.clone()))
                .unwrap_or_else(|e| panic!("{params}: {e}"));
        }
        for params in [json!({ "autoo": true }), json!({ "autoo": false })] {
            let e = Request::from_parts("proxy.generate", Some(params)).unwrap_err();
            assert_eq!(
                e,
                "unknown parameter(s) autoo for proxy.generate; see `vidcut schema proxy.generate`"
            );
        }
    }

    #[test]
    fn an_empty_search_list_is_a_parameter() {
        let request =
            Request::from_parts("media.relink", Some(serde_json::json!({ "search": [] }))).unwrap();
        assert_eq!(
            request,
            Request::MediaRelink {
                media: None,
                path: None,
                search: Vec::new(),
            }
        );
    }

    #[test]
    fn null_params_are_missing_params() {
        let request = Request::from_parts("project.get", Some(serde_json::Value::Null)).unwrap();
        assert_eq!(request, Request::ProjectGet {});
    }

    #[test]
    fn a_bad_parameter_in_apply_names_the_entry() {
        let e = Request::from_parts(
            "apply",
            Some(serde_json::json!({
                "commands": [
                    {"method": "project.get", "params": {}},
                    {"method": "proxy.generate", "params": {"autoo": true}}
                ]
            })),
        )
        .unwrap_err();
        assert_eq!(
            e,
            "entry 2: unknown parameter(s) autoo for proxy.generate; see `vidcut schema proxy.generate`"
        );
    }

    #[test]
    fn an_unknown_method_in_apply_names_the_entry() {
        let e = Request::from_parts(
            "apply",
            Some(serde_json::json!({
                "commands": [
                    {"method": "project.get", "params": {}},
                    {"method": "no.such", "params": {}}
                ]
            })),
        )
        .unwrap_err();
        assert_eq!(
            e,
            "entry 2: unknown method \"no.such\"; see `vidcut schema`"
        );
    }

    #[test]
    fn paths_include_those_of_batched_commands() {
        let mut r = Request::from_parts(
            "apply",
            Some(serde_json::json!({"commands": [
                {"method": "media.add", "params": {"paths": ["a.mp4", "b.mp4"]}},
                {"method": "edit.split", "params": {"at": "1s"}},
                {"method": "timeline.import", "params": {"path": "c.otio", "search": ["d"]}},
            ]})),
        )
        .unwrap();
        let paths: Vec<_> = r.paths_mut().into_iter().map(|p| p.clone()).collect();
        assert_eq!(paths, ["a.mp4", "b.mp4", "c.otio", "d"].map(PathBuf::from));
    }

    #[test]
    fn viewer_set_reads_a_count_without_a_mode() {
        let r = Request::from_parts(
            "viewer.set",
            Some(serde_json::json!({ "display": "timer1" })),
        )
        .unwrap();
        assert_eq!(
            r,
            Request::ViewerSet {
                mode: None,
                display: Some(TimecodeDisplay::Timer1),
                reset_timer1: false,
                paste: None,
                angle: None,
                alone: None,
                multicam: None,
                tracks: None,
                multicam_grid: None,
                multicam_page: None,
            }
        );
    }

    #[test]
    fn viewer_guides_round_trips() {
        let request = Request::from_parts(
            "viewer.guides",
            Some(serde_json::json!({ "framing": "social_9_16", "center": true })),
        )
        .unwrap();
        assert!(matches!(
            request,
            Request::ViewerGuides {
                enabled: None,
                framing: Some(crate::preferences::Framing::Social9_16),
                extents: None,
                action: None,
                title: None,
                center: Some(true),
            }
        ));
        let back = serde_json::to_value(&request).unwrap();
        assert_eq!(back["method"], "viewer.guides");
        assert_eq!(back["params"]["framing"], "social_9_16");
        assert_eq!(back["params"]["center"], true);
        assert!(back["params"].get("enabled").is_none());
    }

    #[test]
    fn viewer_guides_with_no_fields_is_empty() {
        let request = Request::from_parts("viewer.guides", Some(serde_json::json!({}))).unwrap();
        assert!(matches!(
            request,
            Request::ViewerGuides {
                enabled: None,
                framing: None,
                extents: None,
                action: None,
                title: None,
                center: None,
            }
        ));
    }

    #[test]
    fn gui_only_reads_video_only() {
        let request =
            Request::from_parts("gui.only", Some(serde_json::json!({ "video_only": true })))
                .unwrap();
        assert_eq!(
            request,
            Request::GuiOnly {
                video_only: Some(true),
                audio_only: None,
            }
        );
    }

    #[test]
    fn viewer_overlay_with_no_field_toggles() {
        let request =
            Request::from_parts("gui.viewer_overlay", Some(serde_json::json!({}))).unwrap();
        assert_eq!(request, Request::GuiViewerOverlay { on: None });
    }

    #[test]
    fn fast_review_with_no_field_toggles() {
        let request =
            Request::from_parts("player.fast_review", Some(serde_json::json!({}))).unwrap();
        assert_eq!(request, Request::PlayerFastReview { on: None });
    }

    #[test]
    fn viewer_frame_sets_full_screen() {
        let request = Request::from_parts(
            "viewer.frame",
            Some(serde_json::json!({ "mode": "full_screen" })),
        )
        .unwrap();
        assert_eq!(
            request,
            Request::ViewerFrame {
                mode: ViewerFrame::FullScreen,
            }
        );
    }

    #[test]
    fn viewer_frame_sets_the_enhanced_viewer() {
        let request = Request::from_parts(
            "viewer.frame",
            Some(serde_json::json!({ "mode": "enhanced" })),
        )
        .unwrap();
        assert_eq!(
            request,
            Request::ViewerFrame {
                mode: ViewerFrame::Enhanced,
            }
        );
    }

    #[test]
    fn shift_f_toggles_full_screen() {
        assert_eq!(
            viewer_frame_after(ViewerFrame::Page, ViewerFrameKey::FullScreen),
            ViewerFrame::FullScreen
        );
    }

    #[test]
    fn shift_f_again_returns_to_the_page() {
        assert_eq!(
            viewer_frame_after(ViewerFrame::FullScreen, ViewerFrameKey::FullScreen),
            ViewerFrame::Page
        );
    }

    #[test]
    fn alt_f_from_full_screen_opens_the_enhanced_viewer() {
        assert_eq!(
            viewer_frame_after(ViewerFrame::FullScreen, ViewerFrameKey::Enhanced),
            ViewerFrame::Enhanced
        );
    }

    #[test]
    fn escape_leaves_the_enhanced_viewer() {
        assert_eq!(
            viewer_frame_after(ViewerFrame::Enhanced, ViewerFrameKey::Escape),
            ViewerFrame::Page
        );
    }

    #[test]
    fn viewer_guides_is_a_projectless_preference() {
        let request = Request::from_parts("viewer.guides", Some(serde_json::json!({}))).unwrap();
        assert!(request.is_projectless());
        assert!(!request.is_live());
        assert!(!request.is_mutation());
    }
}
