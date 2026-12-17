use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{ClipId, MarkPart, MediaId, TimelineId};
use vidcut_project::sound_sets::DuckSet;
use vidcut_project::speech::{Detect, SpeechParams, SpokenWord};
use vidcut_project::time::{DurationSpec, RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::area::{Area, push_clip_ref, push_clip_refs};
use crate::defaults::{
    black_min, black_share, min_speech, scene_threshold, silence_threshold, speech_threshold,
    storyboard_columns, storyboard_width,
};
use crate::types::{ClipRef, PoolMode, PoolSort, SidecarAction};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum MediaCommand {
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
    MediaGet { media: MediaId },
    /// What a pool item's file says about itself, read from it again: the
    /// container's format, bit rate and tags (creation time, camera make and
    /// model, encoder), and each stream's codec and profile, bit rate, pixel
    /// format, bits, chroma subsampling, color tags, sample rate, channel
    /// layout, language and tags. An image sequence answers for its first
    /// picture.
    #[serde(rename = "media.details")]
    MediaDetails { media: MediaId },
    /// Remove from the pool and from its synced groups. A group with no file
    /// left goes too. The clips and the compound clips that use it stay, and
    /// its clips are offline. Adding its file again brings them back.
    #[serde(rename = "media.remove")]
    MediaRemove { media: OneOrMany<MediaId> },
    /// Point pool items at their files again (re-probed): one at `path`, or
    /// each found by name in the `search` folders and their subfolders.
    /// A file found is relinked only if it is the item's file (the same
    /// size, streams and fingerprint); the result lists the others with
    /// why. A file given as `path` is relinked either way.
    #[serde(rename = "media.relink")]
    MediaRelink {
        /// Media ids. Absent: every item whose file is missing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<OneOrMany<MediaId>>,
        /// The file, for one item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        /// Folders to look in by file name, subfolders too.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        search: Vec<PathBuf>,
    },
    #[serde(rename = "media.rename")]
    MediaRename { media: MediaId, name: String },
    /// Create Subclip: a new pool item that is one part of `media`, with
    /// its own name, marks and markers. Its source frames count from the
    /// start of that part, and edits cannot reach past its ends. Returns
    /// its id.
    #[serde(rename = "media.subclip")]
    MediaSubclip {
        media: MediaId,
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
        media: MediaId,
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
        media: OneOrMany<MediaId>,
        #[serde(default)]
        stream: u32,
        #[serde(flatten)]
        speech: Box<SpeechParams>,
        /// Hear media again that have a transcript made the same way, replacing it.
        #[serde(default)]
        again: bool,
    },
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
        media: Option<MediaId>,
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
        media: MediaId,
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
        media: MediaId,
        #[serde(default)]
        stream: Option<u32>,
    },
    /// Take a pool item's words from one of its kept transcripts (a key from
    /// `media.transcripts.list`). Without `transcript`, the newest one is taken.
    /// Words changed with `media.words.set` stay.
    #[serde(rename = "media.transcripts.main")]
    MediaTranscriptsMain {
        media: MediaId,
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
        media: MediaId,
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
        media: MediaId,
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
        media: OneOrMany<MediaId>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<MediaId>,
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
        media: Option<OneOrMany<MediaId>>,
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
        media: Option<OneOrMany<MediaId>>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<MediaId>,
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
    /// Put media or timelines (`t2`) into a bin (`""`: the top level). A
    /// clip matte goes with its pool item: named with that item, it adds
    /// nothing, and named alone, it is an error.
    #[serde(rename = "media.move")]
    MediaMove {
        media: OneOrMany<vidcut_project::model::PoolItemId>,
        bin: String,
    },
    /// Write playback proxies for video and image sequences. With no `media`,
    /// every such item in the pool. Stills and audio-only files are skipped
    /// then; naming one is an error.
    #[serde(rename = "proxy.generate")]
    ProxyGenerate {
        /// Media ids. Absent: every video and image sequence.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<OneOrMany<MediaId>>,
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
        media: Option<OneOrMany<MediaId>>,
    },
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
    /// Silent stretches (as Ripple Delete Silence finds them) in `media`
    /// (source frames), in `clips` (timeline frames), or in every clip with
    /// sound. A picture clip gives the stretches of its linked sound clips.
    #[serde(rename = "analyze.silence")]
    AnalyzeSilence {
        #[serde(default)]
        media: Option<MediaId>,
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
        media: Option<MediaId>,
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
        media: Option<MediaId>,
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
        media: Option<MediaId>,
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
    MediaCompoundRemove { compound: TimelineId },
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
}

impl Area for MediaCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::MediaAdd { .. } => "media.add",
            Self::MediaAddFolder { .. } => "media.add_folder",
            Self::MediaList {} => "media.list",
            Self::MediaGet { .. } => "media.get",
            Self::MediaDetails { .. } => "media.details",
            Self::MediaRemove { .. } => "media.remove",
            Self::MediaRelink { .. } => "media.relink",
            Self::MediaRename { .. } => "media.rename",
            Self::MediaSubclip { .. } => "media.subclip",
            Self::MediaSubclipSet { .. } => "media.subclip_set",
            Self::MediaTranscribe { .. } => "media.transcribe",
            Self::VoicesList {} => "voices.list",
            Self::VoicesSave { .. } => "voices.save",
            Self::VoicesRename { .. } => "voices.rename",
            Self::VoicesRemove { .. } => "voices.remove",
            Self::MediaLeaveOut { .. } => "media.leave_out",
            Self::MediaTranscriptsList { .. } => "media.transcripts.list",
            Self::MediaTranscriptsMain { .. } => "media.transcripts.main",
            Self::MediaTranscriptsRemove { .. } => "media.transcripts.remove",
            Self::MediaWordsSet { .. } => "media.words.set",
            Self::MediaSet { .. } => "media.set",
            Self::MediaMarksSet { .. } => "media.marks.set",
            Self::MediaFlagsAdd { .. } => "media.flags.add",
            Self::MediaFlagsClear { .. } => "media.flags.clear",
            Self::MediaMarksClear { .. } => "media.marks.clear",
            Self::MediaMove { .. } => "media.move",
            Self::ProxyGenerate { .. } => "proxy.generate",
            Self::ProxyRemove { .. } => "proxy.remove",
            Self::BinsList {} => "bins.list",
            Self::BinsAdd { .. } => "bins.add",
            Self::BinsRemove { .. } => "bins.remove",
            Self::BinsRename { .. } => "bins.rename",
            Self::AnalyzeSilence { .. } => "analyze.silence",
            Self::AnalyzeScenes { .. } => "analyze.scenes",
            Self::AnalyzeBlack { .. } => "analyze.black",
            Self::AnalyzeLoudness { .. } => "analyze.loudness",
            Self::AnalyzeDucking { .. } => "analyze.ducking",
            Self::AnalyzeWords { .. } => "analyze.words",
            Self::MediaCompound { .. } => "media.compound",
            Self::MediaCompoundRemove { .. } => "media.compound_remove",
            Self::RawGet { .. } => "raw.get",
            Self::RawSet { .. } => "raw.set",
            Self::RawReset { .. } => "raw.reset",
            Self::RawSidecar { .. } => "raw.sidecar",
            Self::StoryboardRender { .. } => "storyboard.render",
            Self::PoolSet { .. } => "pool.set",
        }
    }

    fn is_live(&self) -> bool {
        matches!(self, Self::PoolSet { .. })
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::VoicesList {} | Self::VoicesRename { .. } | Self::VoicesRemove { .. }
        )
    }

    fn reads(&self) -> bool {
        if let Self::MediaTranscribe { speech, .. } = self {
            return !speech.speakers;
        }
        matches!(
            self,
            Self::BinsList {}
                | Self::RawGet { .. }
                | Self::AnalyzeWords { .. }
                | Self::MediaTranscriptsList { .. }
                | Self::MediaTranscriptsRemove { .. }
                | Self::MediaList {}
                | Self::MediaGet { .. }
                | Self::MediaDetails { .. }
                | Self::AnalyzeSilence { .. }
                | Self::AnalyzeScenes { .. }
                | Self::AnalyzeBlack { .. }
                | Self::AnalyzeLoudness { .. }
                | Self::AnalyzeDucking { .. }
                | Self::StoryboardRender { .. }
                | Self::VoicesList {}
                | Self::VoicesSave { .. }
                | Self::VoicesRename { .. }
                | Self::VoicesRemove { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::MediaAdd { paths, .. } => paths.iter_mut().collect(),
            Self::MediaRelink { path, search, .. } => {
                path.iter_mut().chain(search.iter_mut()).collect()
            }
            Self::MediaAddFolder { path, .. } => vec![path],
            Self::AnalyzeWords { speech, .. } | Self::MediaTranscribe { speech, .. } => speech
                .model_file
                .iter_mut()
                .chain(speech.vad_file.iter_mut())
                .collect(),
            Self::StoryboardRender { out, .. } => vec![out],
            Self::MediaSet { input_lut, .. } => input_lut
                .iter_mut()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::RawGet { clip } | Self::RawSidecar { clip, .. } => {
                if let Some(clip) = clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::MediaFlagsAdd { clips, .. }
            | Self::MediaFlagsClear { clips, .. }
            | Self::AnalyzeSilence { clips, .. }
            | Self::AnalyzeScenes { clips, .. }
            | Self::AnalyzeBlack { clips, .. }
            | Self::AnalyzeWords { clips, .. }
            | Self::RawSet { clips, .. }
            | Self::RawReset { clips } => {
                if let Some(clips) = clips {
                    push_clip_refs(clips.iter(), out);
                }
            }
            _ => {}
        }
    }
}
