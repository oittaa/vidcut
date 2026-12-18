use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::MediaId;
use vidcut_project::speech::{Detect, SpeechParams};
use vidcut_project::time::{DurationSpec, RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::defaults::{
    black_min, black_share, min_speech, scene_threshold, silence_threshold, speech_threshold,
    storyboard_columns, storyboard_width,
};
use crate::types::{ClipRef, PoolMode, PoolSort, TimelineRef};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MediaAdd {
    pub paths: Vec<PathBuf>,
    /// Into this bin (default: the top level).
    #[serde(default)]
    pub bin: Option<String>,
    /// Each path is a file of a numbered image sequence, added as one clip:
    /// the files numbered in a row around it.
    #[serde(default)]
    pub sequence: bool,
    /// Frame rate of the image sequences (default: the project's).
    #[serde(default)]
    pub fps: Option<Rational>,
    /// Add the files as mattes: with `of`, clip mattes of that pool
    /// item, which take no `bin`; without, timeline mattes. A file that
    /// is already a matte of the same kind gives that item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<vidcut_project::model::Matte>,
}

impl MediaAdd {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            bin: None,
            sequence: false,
            fps: None,
            matte: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MediaSubclip {
    pub media: MediaId,
    /// The source frames of `media` that it holds. Default: between its
    /// marks, or the whole item.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    pub name: String,
    /// The bin it goes in. Default: the bin of `media`.
    #[serde(default)]
    pub bin: Option<String>,
    /// Use Full Clip Extents: it holds the whole file, in place of
    /// `range` and the marks.
    #[serde(default)]
    pub full_extents: bool,
}

impl MediaSubclip {
    pub fn new(media: MediaId, name: impl Into<String>) -> Self {
        Self {
            media,
            range: None,
            name: name.into(),
            bin: None,
            full_extents: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct VoicesSave {
    /// A person from `speakers.list` or by name.
    #[serde(default)]
    pub person: Option<String>,
    /// Pool item id, when enrolling directly from one file instead of
    /// `person`.
    #[serde(default)]
    pub media: Option<MediaId>,
    #[serde(default)]
    pub stream: u32,
    /// Speaker number in `media`'s transcript.
    #[serde(default)]
    pub speaker: Option<u32>,
    /// Start time in seconds of `media`'s sound, paired with `end`.
    #[serde(default)]
    pub start: Option<f64>,
    /// End time in seconds of `media`'s sound, paired with `start`.
    #[serde(default)]
    pub end: Option<f64>,
    /// Existing known voice id or name to add this sample to.
    #[serde(default)]
    pub voice: Option<String>,
    /// Name for the known voice. Defaults to `person`'s name when named.
    #[serde(default)]
    pub name: Option<String>,
    /// Default cue color (`#rrggbb`, `#rgb`, or color name).
    #[serde(default)]
    pub color: Option<String>,
    /// Download the voice signature model if it isn't on this computer yet.
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MediaWordsSet {
    pub media: MediaId,
    #[serde(default)]
    pub stream: u32,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub back: bool,
}

impl MediaWordsSet {
    pub fn new(media: MediaId, start: f64, end: f64) -> Self {
        Self {
            media,
            stream: 0,
            start,
            end,
            from: None,
            text: None,
            back: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MediaSet {
    pub media: OneOrMany<MediaId>,
    /// A color as `clip.set` takes it. Empty string clears it.
    #[serde(default)]
    pub color: Option<String>,
    /// The name of the camera that recorded them, such as a letter or a
    /// number. Empty string clears it.
    #[serde(default)]
    pub camera: Option<String>,
    /// The reel name, such as a camera roll or tape name. Empty string
    /// clears it.
    #[serde(default)]
    pub reel: Option<String>,
    /// Date Created, as `YYYY-MM-DD`. Empty string clears it.
    #[serde(default)]
    pub created: Option<String>,
    /// The scene, such as a number. Empty string clears it.
    #[serde(default)]
    pub scene: Option<String>,
    /// The shot, such as a letter or a number. Empty string clears it.
    #[serde(default)]
    pub shot: Option<String>,
    /// The take, such as a number. Empty string clears it.
    #[serde(default)]
    pub take: Option<String>,
    /// A note on the clip. Empty string clears it.
    #[serde(default)]
    pub comment: Option<String>,
    /// How its pictures' colors are read: `tagged`, as the file says, or
    /// `bt709`, `bt601`, `pq` or `hlg` in place of the file's tags, for a
    /// file whose tags are wrong. The viewer, thumbnails and exports
    /// follow it.
    #[serde(default)]
    pub color_space: Option<vidcut_project::model::ColorSpace>,
    /// Input LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that their
    /// pictures go through just after their conversion into the timeline
    /// color space. Each of their clips on the timeline gets it. A file
    /// that can't be read is refused, with the reason. An empty path
    /// clears it.
    #[serde(default)]
    pub input_lut: Option<PathBuf>,
    /// How the alpha channel of its pictures is read: `none`,
    /// `premultiplied`, `straight` or `invert`. Media with no alpha
    /// channel refuse it.
    #[serde(default)]
    pub alpha_mode: Option<vidcut_project::model::AlphaMode>,
    /// Upscale on or off. Where its pictures are enlarged, they get
    /// the upscaler that `upscaler` names, as much as they need, up to 4
    /// times their source.
    #[serde(default)]
    pub upscale: Option<bool>,
    /// The detail of the classic upscaler: `low`, `medium` or `high`.
    #[serde(default)]
    pub sharpness: Option<vidcut_project::model::Sharpness>,
    /// The upscaler: `project` (the default: the upscaler
    /// of the project settings), `macos` (macOS 26 and later, called AI
    /// there), `ai_slow`, `ai_fast` or `classic`. `ai_slow` and `ai_fast`
    /// are off on macOS.
    /// Where a picture needs enlarging, the viewer and an export refuse
    /// `ai_slow` for HDR media in an HDR timeline, and `macos` for
    /// pictures over 1920x1080 or without macOS 26.
    #[serde(default)]
    pub upscaler: Option<vidcut_project::model::MediaUpscaler>,
    /// Download the weights of the AI upscaler that the media then use,
    /// each checked against its SHA-256, or let macOS download its
    /// super-resolution models, if this computer doesn't have them yet.
    /// Without them, an export with that upscaler is an error that says
    /// what would be downloaded.
    #[serde(default)]
    pub download: bool,
}

impl MediaSet {
    pub fn new(media: OneOrMany<MediaId>) -> Self {
        Self {
            media,
            color: None,
            camera: None,
            reel: None,
            created: None,
            scene: None,
            shot: None,
            take: None,
            comment: None,
            color_space: None,
            input_lut: None,
            alpha_mode: None,
            upscale: None,
            sharpness: None,
            upscaler: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MediaMarksSet {
    /// Media id (`m1`). Omitted when `compound` or `timeline` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    /// A compound clip of the Media tab, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<TimelineRef>,
    /// A timeline of the project, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineRef>,
    /// A split mark: the In or Out of the video or of the audio only
    /// (Mark Split).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<vidcut_project::model::MarkPart>,
    #[serde(rename = "in", default)]
    pub mark_in: Option<TimeSpec>,
    #[serde(default)]
    pub out: Option<TimeSpec>,
    /// The marked duration, as the viewer's Duration field takes it:
    /// the Out moves to the In plus it; with no In, the first frame is
    /// marked In (decision D60). Not with `out`.
    #[serde(default)]
    pub duration: Option<DurationSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AnalyzeSilence {
    #[serde(default)]
    pub media: Option<MediaId>,
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// What counts as silence.
    #[serde(default)]
    pub detect: Detect,
    /// Sound below this level (dBFS) is silence (`detect: level`).
    #[serde(default = "silence_threshold")]
    pub threshold_db: f64,
    /// Speech probability (0..1) from which a moment is speech
    /// (`detect: speech`).
    #[serde(default = "speech_threshold")]
    pub speech_threshold: f64,
    /// Shorter speech doesn't count (`detect: speech`).
    #[serde(default = "min_speech")]
    pub min_speech: TimeSpec,
    /// The shortest silence reported. Default: 30 frames with
    /// `detect: level`, 0.5 s with `detect: speech`.
    #[serde(default)]
    pub min: Option<TimeSpec>,
    /// `detect: speech` hears with transcribe.cpp's library and Silero VAD:
    /// download them if this computer doesn't have them yet, each checked
    /// against its SHA-256. Without it, a missing one is an error that
    /// says what would be downloaded.
    #[serde(default)]
    pub download: bool,
}

impl Default for AnalyzeSilence {
    fn default() -> Self {
        Self {
            media: None,
            clips: None,
            detect: Detect::default(),
            threshold_db: silence_threshold(),
            speech_threshold: speech_threshold(),
            min_speech: min_speech(),
            min: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AnalyzeScenes {
    #[serde(default)]
    pub media: Option<MediaId>,
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// Scene score (0..100) from which a frame starts a new shot.
    #[serde(default = "scene_threshold")]
    pub threshold: f64,
}

impl Default for AnalyzeScenes {
    fn default() -> Self {
        Self {
            media: None,
            clips: None,
            threshold: scene_threshold(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AnalyzeBlack {
    #[serde(default)]
    pub media: Option<MediaId>,
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// Share of a frame's pixels that must be black (0..1).
    #[serde(default = "black_share")]
    pub share: f64,
    /// The shortest stretch reported.
    #[serde(default = "black_min")]
    pub min: TimeSpec,
}

impl Default for AnalyzeBlack {
    fn default() -> Self {
        Self {
            media: None,
            clips: None,
            share: black_share(),
            min: black_min(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AnalyzeWords {
    /// A pool item: its words in source frames, from its transcript.
    #[serde(default)]
    pub media: Option<MediaId>,
    /// With `media`: the sound stream whose transcript is read, counted
    /// from 0. Default: the first one transcribed.
    #[serde(default)]
    pub stream: Option<u32>,
    /// Clips: the words each one shows, in timeline frames, from its
    /// media's transcript.
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// The tracks heard, such as `["A1"]`, muted or not; the others
    /// aren't. Default: the tracks playback hears, those not muted, or
    /// the soloed ones.
    #[serde(default)]
    pub tracks: Option<Vec<crate::types::TrackRef>>,
    #[serde(flatten)]
    pub speech: Box<SpeechParams>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct StoryboardRender {
    pub out: PathBuf,
    /// Pictures per row.
    #[serde(default = "storyboard_columns")]
    pub columns: u32,
    /// Width of each picture.
    #[serde(default = "storyboard_width")]
    pub width: u32,
    /// A picture every this often instead of one per shot.
    #[serde(default)]
    pub every: Option<TimeSpec>,
    #[serde(default)]
    pub range: Option<RangeSpec>,
}

impl StoryboardRender {
    pub fn new(out: PathBuf) -> Self {
        Self {
            out,
            columns: storyboard_columns(),
            width: storyboard_width(),
            every: None,
            range: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PoolSet {
    #[serde(default)]
    pub bin: Option<String>,
    #[serde(default)]
    pub sort: Option<PoolSort>,
    #[serde(default)]
    pub descending: Option<bool>,
    #[serde(default)]
    pub view: Option<PoolMode>,
    /// The search box: only media whose names hold it (any case), from
    /// the bin and the bins inside it. Empty shows everything.
    #[serde(default)]
    pub search: Option<String>,
}
