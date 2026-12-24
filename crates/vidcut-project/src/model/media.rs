use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::Copied;
use crate::time::{Rational, label_frames};

use super::*;

/// A pool item that holds cameras of one moment: rows of files, lined up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SyncGroup {
    /// `g<N>`, never reused.
    pub id: SyncGroupId,
    pub name: String,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// The timecode of its first frame, as a frame count from 00:00:00:00.
    pub start: i64,
    /// Its rows, in camera order. A file can be in more than one group. The
    /// newest group that holds it counts.
    pub rows: Vec<GroupRow>,
    /// The files that the row rule or a drag took off its rows. They are not
    /// in the group, and the Sync Clips icon does not count them as new files.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<MediaId>,
}

impl SyncGroup {
    pub fn clips(&self) -> impl Iterator<Item = &GroupClip> {
        self.rows.iter().flat_map(|r| &r.clips)
    }

    pub fn at_of(&self, media: MediaId) -> Option<i64> {
        self.clips()
            .find(|c| c.media == media)
            .map(GroupClip::start)
    }
}

/// A row of a synced group. The row keeps its files when a camera name
/// changes later, until Auto Sync reads the names again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupRow {
    /// The camera name of its files. Left out for a file with no camera name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// The sync lock: a drag or a nudge in the Sync Clips window does not
    /// move a file of this row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Its files, in time order. They do not overlap.
    pub clips: Vec<GroupClip>,
}

/// The visible part of a file on a row of a synced group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupClip {
    pub media: MediaId,
    /// The frame of the group at which the first visible frame lies.
    pub at: i64,
    /// The frames of far gaps that the group closes before this part. `at`
    /// plus `hidden` is the part's place in real time. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub hidden: i64,
    /// The frames that the file loses at its start. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub head: i64,
    /// The frames that the file loses at its end. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub tail: i64,
}

impl GroupClip {
    pub(crate) fn start(&self) -> i64 {
        self.at - self.head
    }
}

/// The file of a media item and which version of it: a file that was saved
/// again under the same name is another `MediaFile` after a relink.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct MediaFile {
    pub path: PathBuf,
    /// The size of the file, as in its media item. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_size")]
    pub size: u64,
    /// The modification time of the file (Unix ns), as in its media item.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub mtime_ns: i64,
}

fn is_zero_size(n: &u64) -> bool {
    *n == 0
}

impl std::ops::Deref for MediaFile {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for MediaFile {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl<P: Into<PathBuf>> From<P> for MediaFile {
    fn from(path: P) -> Self {
        Self {
            path: path.into(),
            size: 0,
            mtime_ns: 0,
        }
    }
}

/// A media file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Media {
    /// `m<N>`, never reused.
    pub id: MediaId,
    /// Absolute. The project file stores it relative to the project's
    /// folder when the file is in or under it.
    pub path: PathBuf,
    pub name: String,
    /// File size and modification time (Unix ns) when probed; for an image
    /// sequence, the total size of its pictures and the newest of their
    /// times. Used for cache keys and to notice changed or missing files.
    pub size: u64,
    pub mtime_ns: i64,
    /// Date Imported: when it was added to the pool, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "is_zero_size")]
    pub imported_ms: u64,
    pub info: MediaInfo,
    /// Source In/Out (spec §4.4; decision D6: remembered per clip). Edits
    /// without an explicit source range use them. The source frames of a
    /// pool item are the frames of its video at the video's frame rate. A
    /// still or a sound file counts frames of the project.
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// For a numbered image sequence, its files; `path` is the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<ImageSequence>,
    /// How long a still lasts, in seconds: the still duration of the
    /// preferences when it came into the pool (decision D38). Left out for
    /// other files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_secs: Option<f64>,
    /// A smaller copy the preview can play. Absent until one is generated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Its Clip Color (spec §3), which its clips show unless they have
    /// their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its flags (`media.flags.add`): marker colors, each one time at most,
    /// in the order of the marker colors. Each of its clips shows them.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// The name of the camera that recorded it: text, such as a letter or a
    /// number. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Its reel name: text, such as a camera roll or tape name. Left out
    /// until `media.set` or container metadata gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reel: Option<String>,
    /// Date Created, as `YYYY-MM-DD`. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// Its scene: text, such as a number. Left out until `media.set` gives
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Its shot: text, such as a letter or a number. Left out until
    /// `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    /// Its take: text, such as a number. Left out until `media.set` gives
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<String>,
    /// A note on the clip. Left out until `media.set` gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// SHA-256 of the file when it was added or relinked
    /// ([`fingerprint`](crate::fingerprint)): of the whole file up to
    /// 10 MiB (its `sha256sum`), else of 1 MiB from its start, middle and
    /// end; for an image sequence, of its first, middle and last pictures'.
    /// Relinking checks the files it finds against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// How its pictures' colors are read: as the file's tags say, or as this
    /// says in their place, for a file whose tags are wrong.
    #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
    pub color_space: ColorSpace,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that its pictures go through
    /// just after their conversion into the timeline color space. Each of its
    /// clips on the timeline gets it in place of the project's input LUT. Left
    /// out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<PathBuf>,
    /// How the alpha channel of its pictures is read. Left out while it is
    /// `straight`.
    #[serde(default, skip_serializing_if = "AlphaMode::is_straight")]
    pub alpha_mode: AlphaMode,
    /// Upscale: its pictures are enlarged with an AI upscaler or the
    /// classic one, as much as they need, before they are fitted. Absent
    /// while it is off.
    #[serde(default, skip_serializing_if = "MediaUpscale::is_off")]
    pub upscale: MediaUpscale,
    /// Source frames left out of every edit of this media (`media.leave_out`,
    /// Delete in the Transcription window), each `[start, end)`, in order and
    /// apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<(i64, i64)>,
    /// The words this project takes from the transcripts of each sound
    /// stream: which transcript, and the words changed in it
    /// (`media.transcripts.main`, `media.words.set`). Left out while the
    /// newest transcript is taken as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<ChosenWords>,
    /// A subtitle file (SRT, SRTX, WebVTT, TTML): what was read from it when it
    /// was added or relinked. It has no pictures or sound; its cues are read
    /// again when it is placed on a subtitle track (`subtitles.import` with
    /// `media`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleFile>,
    /// A bundled font file (TTF, OTF, TTC, OTC) stored in the pool so titles
    /// and subtitles using its family stay portable across machines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<FontFile>,
    /// For a subclip (`media.subclip`), the part of the file it is. Its
    /// source frames count from the start of that part. Left out for a
    /// whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subclip: Option<Subclip>,
    /// The markers on this source clip, at its source frames (`markers.add`
    /// with `media`), in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// It is not in the pool: `media.remove` took it out while clips or
    /// compound clips still use it. Those clips are offline. Adding its file
    /// again puts it back. Left out while it is in the pool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// It is a matte: a clip matte of one pool item, or a timeline matte.
    /// Left out for other media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    /// The remote versions of the grades of its clips, the default version
    /// first. The clips that use the same remote version share its grade,
    /// in every timeline. Left out while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_versions: Vec<Copied<GradeVersion>>,
}

/// A font file in the media pool, as the text of a render plan uses it.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct ProjectFont {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
}

/// Metadata read from a bundled font file in the media pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FontFile {
    pub family: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub families: Vec<String>,
    pub weight: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    pub style: String,
}

impl FontFile {
    pub(crate) fn matches_family(&self, name: &str) -> bool {
        let needle = name.trim().to_lowercase();
        !needle.is_empty()
            && (self.family.trim().to_lowercase() == needle
                || self
                    .families
                    .iter()
                    .any(|f| f.trim().to_lowercase() == needle))
    }
}

/// What a matte belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Matte {
    /// The pool item that it is a clip matte of. The pool shows it under
    /// that item. Left out for a timeline matte, which the pool shows as an
    /// item of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<MediaId>,
}

/// The part of a file that a subclip is, in frames from the file's first
/// frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Subclip {
    /// The first frame of the part.
    pub start: i64,
    /// The frame after the last frame of the part.
    pub end: i64,
    /// The frame rate that `start` and `end` count: the rate of the video,
    /// or for a still or a sound file the project's rate when the part was
    /// set.
    pub rate: Rational,
}

impl Subclip {
    pub fn same_part(self, other: Self) -> bool {
        let at = |f: i64, r: Rational, o: Rational| {
            i128::from(f) * i128::from(r.den()) * i128::from(o.num())
        };
        at(self.start, self.rate, other.rate) == at(other.start, other.rate, self.rate)
            && at(self.end, self.rate, other.rate) == at(other.end, other.rate, self.rate)
    }

    pub(crate) fn at(self, rate: Rational) -> (i64, i64) {
        (
            crate::time::rescale(self.start, self.rate, rate),
            crate::time::rescale(self.end, self.rate, rate),
        )
    }
}

/// The words a project takes from the transcripts of one sound stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChosenWords {
    pub stream: u32,
    /// The kept transcript that the words come from (a key from
    /// `media.transcripts.list`). Left out to take the newest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// Stretches whose words come from somewhere else than the main
    /// transcript, in order and apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<WordsChange>,
}

/// Words that take the place of the main transcript's words from `start` to
/// `end`: each word whose middle is in that time goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WordsChange {
    /// Seconds of the file's sound.
    pub start: f64,
    pub end: f64,
    /// The words put in their place, in seconds of the file's sound.
    pub words: Vec<ChangedWord>,
    /// The kept transcript the words were taken from. Left out for words
    /// that were typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// One word of a [`WordsChange`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// It follows the word before it without a space.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
}

/// The format of a subtitle file vidcut reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleFileFormat {
    /// SubRip (`.srt`).
    Srt,
    /// Extended SubRip with a speaker line before each cue's text (`.srtx`).
    Srtx,
    /// WebVTT (`.vtt`, `.webvtt`).
    Vtt,
    /// TTML (`.ttml`, `.dfxp`, `.xml`, IMSC1 too).
    Ttml,
}

/// A subtitle file in the Media tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleFile {
    pub format: SubtitleFileFormat,
    /// The text encoding it was read in, such as UTF-8 or Windows-1252.
    pub encoding: String,
    /// How many cues it holds.
    pub cues: usize,
    /// The language it names, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Its first cue's text, without styling.
    pub first: String,
    /// What reading it found wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub fn uncovered(a: i64, b: i64, spans: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let mut out = Vec::new();
    let mut at = a;
    for (s, e) in spans {
        if e <= at || s >= b {
            continue;
        }
        if s > at {
            out.push((at, s));
        }
        at = e;
        if at >= b {
            break;
        }
    }
    if at < b {
        out.push((at, b));
    }
    out
}

/// Upscale of a media item: on or off, and its upscaler.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct MediaUpscale {
    pub on: bool,
    pub sharpness: Sharpness,
    pub upscaler: MediaUpscaler,
}

impl MediaUpscale {
    pub fn is_off(&self) -> bool {
        !self.on
    }
}

/// How Upscale enlarges a picture, with the upscaler that runs on this
/// computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Upscale {
    pub on: bool,
    pub sharpness: Sharpness,
    pub upscaler: Upscaler,
}

impl Upscale {
    pub fn is_off(&self) -> bool {
        !self.on
    }

    pub fn ai(&self) -> bool {
        self.on && self.upscaler != Upscaler::Classic
    }

    pub fn model_name(&self) -> String {
        match (self.upscaler, self.sharpness) {
            (Upscaler::Classic, Sharpness::Low) => "Classic, sharpness low".into(),
            (Upscaler::Classic, Sharpness::Medium) => "Classic, sharpness medium".into(),
            (Upscaler::Classic, Sharpness::High) => "Classic, sharpness high".into(),
            (u, _) => u.model_name().into(),
        }
    }
}

/// The upscaler.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Upscaler {
    /// The super-resolution scaler of macOS 26 and later, for pictures up
    /// to 1920x1080. It enlarges by a factor that macOS offers, and the
    /// result is fitted. It reads the frames of a clip in order from its
    /// first frame. macOS downloads its models only with `download`. The
    /// upscaler of Auto on macOS, where the app calls it AI.
    #[cfg_attr(target_os = "macos", default)]
    Macos,
    /// A diffusion network (FlashVSR+ Turbo) on the GPU, for SDR and HDR
    /// pictures: slow, with more detail. It reads the frames of a clip in
    /// order from its first frame. Its weights (7.0 GB) download at their
    /// first use. Off on macOS.
    AiSlow,
    /// A neural network (NanoVSR 5.4M) on the GPU, for SDR and HDR pictures.
    /// It reads 15 frames at a time. Its weights (25 MB) download at their
    /// first use. The upscaler of Auto elsewhere. Off on macOS.
    #[cfg_attr(not(target_os = "macos"), default)]
    AiFast,
    /// The classic upscalers, on the GPU.
    Classic,
}

impl Upscaler {
    pub fn model_name(self) -> &'static str {
        match self {
            Self::AiFast => "AI Fast (NanoVSR 5.4M)",
            Self::AiSlow => "AI Slow (FlashVSR+ Turbo)",
            Self::Macos => "AI (macOS super resolution)",
            Self::Classic => "Classic",
        }
    }
}

/// The upscaler of a media item's Upscale: the project's, or one of
/// its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaUpscaler {
    /// The upscaler of the project settings.
    #[default]
    Project,
    /// The super-resolution scaler of macOS: on macOS only.
    Macos,
    /// FlashVSR+ Turbo on the GPU: off on macOS.
    AiSlow,
    /// NanoVSR 5.4M on the GPU: off on macOS.
    AiFast,
    /// The classic upscalers.
    Classic,
}

impl MediaUpscaler {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Macos => "macos",
            Self::AiSlow => "ai_slow",
            Self::AiFast => "ai_fast",
            Self::Classic => "classic",
        }
    }

    pub fn upscaler(self) -> Option<Upscaler> {
        match self {
            Self::Project => None,
            Self::Macos => Some(Upscaler::Macos),
            Self::AiSlow => Some(Upscaler::AiSlow),
            Self::AiFast => Some(Upscaler::AiFast),
            Self::Classic => Some(Upscaler::Classic),
        }
    }
}

/// What the render cache makes: the frames on disk that the viewer plays
/// in place of the frames that are slow to make. Exports do not use it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderCache {
    /// No render cache.
    #[default]
    Off,
    /// The parts that are slow to make: the clips set to `on`, the effects
    /// with `render_cache`, slow media, speed changes, Retime Processes, AI
    /// Upscale, transitions, opacity and composite modes.
    Smart,
    /// The clips set to `on`, the effects with `render_cache`, and the
    /// kinds that the preferences turn on. A track with `render_cache` off
    /// gives none of its speed changes, Retime Processes, transitions,
    /// opacity and composite modes.
    User,
}

impl RenderCache {
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Smart => "Smart",
            Self::User => "User",
        }
    }
}

/// How a clip's sound keeps its pitch at a speed change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ElasticWave {
    /// Elastic Wave is off. The sound does not play the speed keyframes:
    /// it plays at 100%. A speed with no keyframes keeps its pitch.
    #[default]
    Off,
    /// For speech and singing. The pitch stays.
    Voice,
    /// For music and effects. The pitch stays.
    GeneralPurpose,
    /// The pitch goes up and down with the speed.
    Varispeed,
}

impl ElasticWave {
    pub const ALL: [Self; 4] = [
        Self::Off,
        Self::Voice,
        Self::GeneralPurpose,
        Self::Varispeed,
    ];

    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Voice => "Voice",
            Self::GeneralPurpose => "General Purpose",
            Self::Varispeed => "Varispeed",
        }
    }
}

/// A clip's Render Cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipCache {
    /// As the mode of the project gives.
    #[default]
    Auto,
    /// Rendered in the Smart mode and in the User mode.
    On,
    /// Its slow media and AI Upscale are not rendered. Speed changes,
    /// Retime Processes, transitions, opacity and composite modes still
    /// are.
    Off,
}

impl ClipCache {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "On",
            Self::Off => "Off",
        }
    }
}

/// The project's upscaler, for the media that follow it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectUpscaler {
    /// The AI upscaler of the computer that plays or exports: the scaler of
    /// macOS on macOS, AI Fast elsewhere.
    #[default]
    Auto,
    /// The super-resolution scaler of macOS: on macOS only.
    Macos,
    /// FlashVSR+ Turbo on the GPU: off on macOS.
    AiSlow,
    /// NanoVSR 5.4M on the GPU: off on macOS.
    AiFast,
    /// The classic upscalers.
    Classic,
}

impl ProjectUpscaler {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Macos => "macos",
            Self::AiSlow => "ai_slow",
            Self::AiFast => "ai_fast",
            Self::Classic => "classic",
        }
    }

    pub(crate) fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn upscaler(self) -> Upscaler {
        match self {
            Self::Auto => Upscaler::default(),
            Self::Macos => Upscaler::Macos,
            Self::AiSlow => Upscaler::AiSlow,
            Self::AiFast => Upscaler::AiFast,
            Self::Classic => Upscaler::Classic,
        }
    }
}

/// How much detail Upscale gives the enlarged pictures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sharpness {
    Low,
    #[default]
    Medium,
    High,
}

impl Sharpness {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// How the angles of a multicam clip line up: by their start timecodes, so
/// that the In or the Out marks of the items meet, by their sound, or so
/// that the first marker of each item meets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleSync {
    #[default]
    Timecode,
    In,
    Out,
    Sound,
    Marker,
}

/// How a multicam clip maps its angles' audio onto timeline tracks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MulticamAudio {
    #[default]
    Source,
    Reference,
    Adaptive,
    All,
}

impl MulticamAudio {
    pub fn is_source(&self) -> bool {
        *self == Self::Source
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaTags {
    pub camera: Option<String>,
    pub reel: Option<String>,
    pub scene: Option<String>,
    pub take: Option<String>,
    pub comment: Option<String>,
}

/// Which parts of a multicam clip a cut or a switch of angle changes: the
/// picture and the sound, the picture only, or the sound only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleTracks {
    #[default]
    Both,
    Video,
    Audio,
}

/// The angle to show: its number from 1, or `next` or `previous`. After the
/// last angle, `next` gives Angle 1, and before Angle 1, `previous` gives
/// the last angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum AngleChoice {
    Number(u32),
    Step(AngleStep),
}

impl<'de> Deserialize<'de> for AngleChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Given {
            Number(u32),
            Text(String),
        }
        match Given::deserialize(d)? {
            Given::Number(n) => Ok(Self::Number(n)),
            Given::Text(t) => match t.trim() {
                "next" => Ok(Self::Step(AngleStep::Next)),
                "previous" => Ok(Self::Step(AngleStep::Previous)),
                n => n.parse().map(Self::Number).map_err(|_| {
                    serde::de::Error::custom(format!(
                        "angle {t:?}: give a number from 1, next or previous"
                    ))
                }),
            },
        }
    }
}

/// The next or the previous angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AngleStep {
    Next,
    Previous,
}

/// How many angles the multicam grid shows at once. `default` is the
/// smallest square grid that holds all the angles, up to 5x5. `1x2` shows two
/// angles side by side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum MulticamGrid {
    #[default]
    #[serde(rename = "default")]
    Fit,
    #[serde(rename = "1x1")]
    One,
    #[serde(rename = "1x2")]
    Two,
    #[serde(rename = "2x2")]
    Four,
    #[serde(rename = "3x3")]
    Nine,
    #[serde(rename = "4x4")]
    Sixteen,
    #[serde(rename = "5x5")]
    TwentyFive,
}

impl MulticamGrid {
    pub const ALL: [Self; 7] = [
        Self::Fit,
        Self::One,
        Self::Two,
        Self::Four,
        Self::Nine,
        Self::Sixteen,
        Self::TwentyFive,
    ];

    pub fn shape(self, angles: u32) -> (usize, usize) {
        match self {
            Self::Fit => {
                let n = (1..=5).find(|n| n * n >= angles as usize).unwrap_or(5);
                (n, n)
            }
            Self::One => (1, 1),
            Self::Two => (2, 1),
            Self::Four => (2, 2),
            Self::Nine => (3, 3),
            Self::Sixteen => (4, 4),
            Self::TwentyFive => (5, 5),
        }
    }

    pub fn cells(self, angles: u32) -> usize {
        let (columns, rows) = self.shape(angles);
        columns * rows
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fit => "Default",
            Self::One => "1x1",
            Self::Two => "1x2",
            Self::Four => "2x2",
            Self::Nine => "3x3",
            Self::Sixteen => "4x4",
            Self::TwentyFive => "5x5",
        }
    }

    pub fn pages(self, angles: u32) -> u32 {
        (angles as usize).div_ceil(self.cells(angles)).max(1) as u32
    }
}

/// How a media item's pictures' colors are read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorSpace {
    /// As the file's color tags say.
    #[default]
    Tagged,
    /// SDR in BT.709, as HD video is.
    Bt709,
    /// SDR in BT.601, as SD video is.
    Bt601,
    /// HDR in BT.2100 PQ, as HDR10 is.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
}

impl ColorSpace {
    pub fn is_tagged(&self) -> bool {
        *self == Self::Tagged
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Tagged => "tagged",
            Self::Bt709 => "bt709",
            Self::Bt601 => "bt601",
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }

    pub fn hdr(self) -> Option<Hdr> {
        match self {
            Self::Pq => Some(Hdr::Pq),
            Self::Hlg => Some(Hdr::Hlg),
            _ => None,
        }
    }
}

/// How the alpha channel of a picture is read, over the picture below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlphaMode {
    /// The alpha is left out: the picture is opaque.
    None,
    /// Color + below x (1 - alpha), at most 1.
    Premultiplied,
    /// Below + (color - below) x alpha.
    #[default]
    Straight,
    /// Below + (color - below) x (1 - alpha).
    Invert,
}

impl AlphaMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Premultiplied => "premultiplied",
            Self::Straight => "straight",
            Self::Invert => "invert",
        }
    }
}

impl AlphaMode {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::Premultiplied,
        Self::Straight,
        Self::Invert,
    ];

    pub fn is_straight(&self) -> bool {
        *self == Self::Straight
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Premultiplied => "Premultiplied",
            Self::Straight => "Straight",
            Self::Invert => "Invert",
        }
    }
}

/// The timeline color space. Every dissolve, wipe, placed picture, title
/// and subtitle mixes in it, and each export converts the mixed frame to
/// its own colors (decision D50).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineColors {
    /// HDR when more than half of the timeline's pictures are HDR: HLG when
    /// every HDR picture is HLG, else PQ. Otherwise SDR.
    #[default]
    Auto,
    /// SDR in BT.709: HDR pictures are tone-mapped.
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
    /// DaVinci Wide Gamut with DaVinci Intermediate log encoding.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
}

impl TimelineColors {
    pub(crate) fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// The output color space of exports. When left at `same_as_timeline`, each
/// export targets the timeline color space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputColors {
    /// Match the timeline color space.
    #[default]
    SameAsTimeline,
    /// SDR in BT.709.
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
}

impl OutputColors {
    pub(crate) fn is_same(&self) -> bool {
        *self == Self::SameAsTimeline
    }

    pub fn space(self) -> Option<TimelineSpace> {
        match self {
            Self::SameAsTimeline => None,
            Self::Sdr => Some(TimelineSpace::Sdr),
            Self::P3D65 => Some(TimelineSpace::P3D65),
            Self::P3D65Gamma24 => Some(TimelineSpace::P3D65Gamma24),
            Self::P3Dci => Some(TimelineSpace::P3Dci),
            Self::P3D60 => Some(TimelineSpace::P3D60),
            Self::Rec2020 => Some(TimelineSpace::Rec2020),
            Self::Pq => Some(TimelineSpace::Pq),
            Self::Hlg => Some(TimelineSpace::Hlg),
        }
    }

    pub fn title(self) -> &'static str {
        match self.space() {
            None => "Same as Timeline",
            Some(space) => space.title(),
        }
    }
}

/// A resolved timeline color space: the space every mix, grade and effect
/// works in (decision D50).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSpace {
    /// SDR in BT.709.
    #[default]
    Sdr,
    /// P3 primaries with D65 white and gamma 2.6.
    P3D65,
    /// P3 primaries with D65 white and gamma 2.4.
    P3D65Gamma24,
    /// P3 primaries with DCI white and gamma 2.6.
    P3Dci,
    /// P3 primaries with D60 white and gamma 2.6.
    P3D60,
    /// SDR in Rec.2020 with gamma 2.4.
    Rec2020,
    /// HDR in BT.2100 PQ.
    Pq,
    /// HDR in BT.2100 HLG.
    Hlg,
    /// DaVinci Wide Gamut with DaVinci Intermediate log encoding.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
}

impl TimelineSpace {
    pub fn is_sdr(&self) -> bool {
        *self == Self::Sdr
    }

    pub fn is_sdr_range(self) -> bool {
        matches!(
            self,
            Self::Sdr
                | Self::P3D65
                | Self::P3D65Gamma24
                | Self::P3Dci
                | Self::P3D60
                | Self::Rec2020
        )
    }

    pub fn gamma(self) -> Option<f64> {
        match self {
            Self::Sdr | Self::P3D65Gamma24 | Self::Rec2020 => Some(2.4),
            Self::P3D65 | Self::P3Dci | Self::P3D60 => Some(2.6),
            Self::Pq | Self::Hlg | Self::DaVinciWideGamut => None,
        }
    }

    pub fn is_wide(self) -> bool {
        self == Self::DaVinciWideGamut
    }

    pub fn preserves_hdr(self) -> bool {
        matches!(self, Self::Pq | Self::Hlg | Self::DaVinciWideGamut)
    }

    pub fn hdr(self) -> Option<Hdr> {
        match self {
            Self::Pq => Some(Hdr::Pq),
            Self::Hlg => Some(Hdr::Hlg),
            _ => None,
        }
    }

    pub fn from_hdr(hdr: Option<Hdr>) -> Self {
        match hdr {
            None => Self::Sdr,
            Some(Hdr::Pq) => Self::Pq,
            Some(Hdr::Hlg) => Self::Hlg,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sdr => "sdr",
            Self::P3D65 => "p3_d65",
            Self::P3D65Gamma24 => "p3_d65_gamma24",
            Self::P3Dci => "p3_dci",
            Self::P3D60 => "p3_d60",
            Self::Rec2020 => "rec2020",
            Self::Pq => "pq",
            Self::Hlg => "hlg",
            Self::DaVinciWideGamut => "davinci_wide_gamut",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::P3D65 => "P3-D65",
            Self::P3D65Gamma24 => "P3-D65 Gamma 2.4",
            Self::P3Dci => "P3-DCI",
            Self::P3D60 => "P3-D60",
            Self::Rec2020 => "Rec.2020 SDR",
            Self::Pq => "HDR PQ",
            Self::Hlg => "HDR HLG",
            Self::DaVinciWideGamut => "DaVinci Wide Gamut",
        }
    }
}

/// A playback proxy of a pool item: an easy-to-play file whose frames carry
/// the source's presentation timestamps (decision D41).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Proxy {
    /// The proxy file's name. Each computer looks for it in its own proxy
    /// folder (preferences `playback_files.folder`), so the project names no
    /// computer's folder.
    pub file: String,
    /// [`Media::size`] when the proxy was made.
    pub source_size: u64,
    /// [`Media::mtime_ns`] when the proxy was made. A different size or
    /// time means the source changed and the proxy is stale.
    pub source_mtime_ns: i64,
    pub width: u32,
    pub height: u32,
    /// Encoder name, e.g. `h264`.
    pub codec: String,
    /// [`Media::color_space`] when the proxy was made. A different one means
    /// the proxy is stale.
    #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
    pub color_space: ColorSpace,
}

impl Media {
    pub fn new(id: MediaId, path: PathBuf) -> Self {
        Self {
            id,
            path,
            name: Default::default(),
            size: Default::default(),
            mtime_ns: Default::default(),
            imported_ms: Default::default(),
            info: Default::default(),
            marks: Default::default(),
            bin: Default::default(),
            sequence: Default::default(),
            still_secs: Default::default(),
            proxy: Default::default(),
            color: Default::default(),
            flags: Default::default(),
            camera: Default::default(),
            reel: Default::default(),
            created: Default::default(),
            scene: Default::default(),
            shot: Default::default(),
            take: Default::default(),
            comment: Default::default(),
            fingerprint: Default::default(),
            color_space: Default::default(),
            input_lut: Default::default(),
            alpha_mode: Default::default(),
            upscale: Default::default(),
            left_out: Default::default(),
            words: Default::default(),
            subtitles: Default::default(),
            font: Default::default(),
            subclip: Default::default(),
            markers: Default::default(),
            removed: Default::default(),
            matte: Default::default(),
            remote_versions: Default::default(),
        }
    }

    pub fn aspect(&self) -> Option<f32> {
        let v = self.info.video.as_ref()?;
        let sar = if v.sar[0] > 0 && v.sar[1] > 0 {
            v.sar[0] as f32 / v.sar[1] as f32
        } else {
            1.0
        };
        let (w, h) = (v.width as f32 * sar, v.height.max(1) as f32);
        let aspect = if v.rotation % 180 == 90 { h / w } else { w / h };
        Some(aspect.clamp(0.1, 10.0))
    }

    pub fn input_lut_in<'a>(&'a self, settings: &'a Settings) -> Option<&'a Path> {
        self.input_lut.as_deref().or(settings.input_lut.as_deref())
    }

    pub fn opaque(&self) -> bool {
        self.info
            .video
            .as_ref()
            .is_some_and(|v| !v.alpha || self.alpha_mode == AlphaMode::None)
    }

    pub fn video_as_read(&self) -> Option<VideoInfo> {
        let mut v = self.info.video.clone()?;
        if !self.color_space.is_tagged() {
            v.hdr = self.color_space.hdr();
            v.mastering = None;
            v.light = None;
            v.hdr10plus = false;
            v.dolby_vision = None;
        }
        Some(v)
    }

    pub fn is_still(&self) -> bool {
        self.info.video.as_ref().is_some_and(|v| v.still)
    }

    pub fn is_sound(&self) -> bool {
        self.info.video.is_none() && !self.info.audio.is_empty()
    }

    pub fn is_font(&self) -> bool {
        self.font.is_some()
    }

    pub fn skipped(&self) -> f64 {
        self.subclip.map_or(0.0, |s| s.rate.frames_to_secs(s.start))
    }

    pub fn file(&self) -> MediaFile {
        MediaFile {
            path: self.path.clone(),
            size: self.size,
            mtime_ns: self.mtime_ns,
        }
    }

    pub fn origin(&self) -> f64 {
        let first = self
            .info
            .video
            .as_ref()
            .map(|v| v.first_pts)
            .or_else(|| self.info.audio.first().map(|a| a.first_pts))
            .unwrap_or(0.0);
        first + self.skipped()
    }

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        let file = self.info.timecode.map_or(0.0, |tc| tc.frames_at(fps));
        file + self.skipped_at(fps)
    }

    pub fn skipped_at(&self, fps: Rational) -> f64 {
        self.subclip.map_or(0.0, |s| {
            let per = fps.over(s.rate);
            (s.start * per.num()) as f64 / per.den() as f64
        })
    }

    pub fn rate(&self, fps: Rational) -> Rational {
        match &self.info.video {
            Some(v) if !v.still => v.fps,
            Some(_) | None => fps,
        }
    }

    pub fn sequence_file(&self, k: u64) -> Option<PathBuf> {
        let s = self.sequence.as_ref()?;
        Some(s.file(self.path.parent().unwrap_or(Path::new("")), k))
    }

    pub fn fresh_proxy(&self) -> Option<&Proxy> {
        self.proxy.as_ref().filter(|p| {
            p.source_size == self.size
                && p.source_mtime_ns == self.mtime_ns
                && p.color_space == self.color_space
        })
    }
}

pub const FRAME_PAD_MAX: usize = 32;

pub fn padded_frame(n: u64, width: usize) -> String {
    format!("{n:0width$}", width = width.min(FRAME_PAD_MAX))
}

/// Numbered image files making one clip: the pictures of a render
/// or a scan, one file per frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct ImageSequence {
    /// The files' name with the number as FFmpeg's image2 demuxer reads it:
    /// `%06d` for six zero-padded digits, `%d` for unpadded ones, `%%` for
    /// a percent sign (`frame_%06d.png`).
    pub pattern: String,
    /// The first file's number, and how many files follow in a row.
    pub first: u64,
    pub count: u64,
}

impl ImageSequence {
    fn fill(&self, mut number: impl FnMut(usize) -> String) -> String {
        let mut out = String::with_capacity(self.pattern.len() + 16);
        let mut rest = self.pattern.as_str();
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            if let Some(r) = rest.strip_prefix('%') {
                out.push('%');
                rest = r;
                continue;
            }
            let digits = rest.find('d').unwrap_or(0);
            let width = rest[..digits]
                .parse::<usize>()
                .unwrap_or(0)
                .min(FRAME_PAD_MAX);
            out.push_str(&number(width));
            rest = &rest[(digits + 1).min(rest.len())..];
        }
        out.push_str(rest);
        out
    }

    pub fn parts(&self) -> (String, usize, String) {
        let mut width = None;
        let marked = self.fill(|w| {
            width = Some(w);
            "\u{0}".into()
        });
        let (prefix, suffix) = marked.split_once('\u{0}').unwrap_or((&marked, ""));
        (prefix.to_string(), width.unwrap_or(0), suffix.to_string())
    }

    pub fn name(&self, n: u64) -> String {
        self.fill(|w| padded_frame(n, w))
    }

    pub fn display(&self) -> String {
        let last = self.first + self.count.saturating_sub(1);
        self.fill(|w| {
            format!(
                "[{}-{}]",
                padded_frame(self.first, w),
                padded_frame(last, w)
            )
        })
    }

    pub fn file(&self, dir: &Path, k: u64) -> PathBuf {
        dir.join(self.name(self.first + k))
    }
}

/// What the media layer found out about a file (stored so headless edits never
/// need to re-probe).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MediaInfo {
    /// Demuxer name(s), e.g. `mov,mp4,m4a,3gp,3g2,mj2`.
    pub format: String,
    /// Container duration in seconds.
    pub duration: f64,
    /// Container start time in seconds.
    pub start_time: f64,
    pub video: Option<VideoInfo>,
    pub audio: Vec<AudioInfo>,
    /// Where the file's own clock starts: a camera's start timecode, a sound
    /// recorder's time of day. Timeline interchange counts source positions
    /// from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<StartTimecode>,
}

/// A media file's start timecode: `count` units at `rate` from midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartTimecode {
    /// Video frames (a recorded timecode, drop-frame counted out), or audio
    /// samples (a broadcast WAV's time reference).
    pub count: i64,
    /// The video's frame rate, or the sample rate.
    pub rate: Rational,
    /// The file counts its timecode drop-frame (`01:00:00;00`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
}

impl StartTimecode {
    pub fn label_seconds(&self) -> f64 {
        let frames = label_frames(self.count, self.rate, self.drop_frame);
        frames as f64 / self.rate.timecode_base() as f64
    }

    pub fn frames_at(&self, fps: Rational) -> f64 {
        if self.rate == fps {
            return self.count as f64;
        }
        let n = i128::from(self.count) * i128::from(self.rate.den()) * i128::from(fps.num());
        let d = i128::from(self.rate.num()) * i128::from(fps.den());
        n as f64 / d as f64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VideoInfo {
    pub codec: String,
    /// Codec profile name reported by the stream, such as `High`, `Main 10` or
    /// `HQ`. Left out when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Codec level integer from the stream parameters (`40` for H.264 L4.0,
    /// `153` for H.265 L5.1). Left out when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    pub width: u32,
    pub height: u32,
    /// Sample aspect ratio `[num, den]`.
    pub sar: [i32; 2],
    pub pix_fmt: String,
    /// Average frame rate, snapped to a standard rate when within 0.1%.
    pub fps: Rational,
    /// Variable frame rate.
    pub vfr: bool,
    /// Raw timestamp of the first frame in seconds (`o` in the time map).
    pub first_pts: f64,
    /// Seconds from the first frame's start to the last frame's end.
    pub duration: f64,
    /// Clockwise rotation (0, 90, 180 or 270) that shows the stored pictures
    /// upright: phones store portrait video sideways with this.
    pub rotation: u16,
    /// For interlaced video, the field shown first; `None` when progressive.
    pub fields: Option<FieldOrder>,
    /// The HDR transfer; `None` for SDR video.
    pub hdr: Option<Hdr>,
    /// A single picture (a still image file): it lasts as long as an edit
    /// makes it, and `fps` and `duration` mean nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still: bool,
    /// The display the pictures were mastered on, as the file says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mastering: Option<MasteringDisplay>,
    /// Content light levels, as the file says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<LightLevel>,
    /// HDR10+ dynamic metadata (SMPTE ST 2094-40) on the frames.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr10plus: bool,
    /// The pictures have an alpha channel: they show the tracks below
    /// where they are transparent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha: bool,
    /// Dolby Vision on the frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dolby_vision: Option<DolbyVision>,
    /// Camera Raw metadata discovered when probing a RAW clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<crate::camera_raw::RawInfo>,
}

/// The display HDR pictures were mastered on (SMPTE ST 2086): its color
/// volume.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MasteringDisplay {
    /// Red, green and blue primaries as CIE 1931 `[x, y]`.
    pub primaries: [[f64; 2]; 3],
    /// White point as CIE 1931 `[x, y]`.
    pub white: [f64; 2],
    /// Luminance range, cd/m².
    pub min_nits: f64,
    pub max_nits: f64,
}

/// Content light levels (CTA-861.3), cd/m²: the brightest pixel of all
/// frames, and the brightest frame on average.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LightLevel {
    pub max_cll: u32,
    pub max_fall: u32,
}

/// Dolby Vision in a stream: its profile (5, 8, 10, …) and the base layer's
/// signal compatibility (8.1: HDR10, 8.4: HLG).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DolbyVision {
    pub profile: u8,
    pub compatibility: u8,
}

impl DolbyVision {
    pub fn of_output(av1: bool, hdr: Hdr) -> Self {
        Self {
            profile: if av1 { 10 } else { 8 },
            compatibility: match hdr {
                Hdr::Pq => 1,
                Hdr::Hlg => 4,
            },
        }
    }

    pub fn needs_reshaping(self) -> bool {
        matches!((self.profile, self.compatibility), (5, _) | (10, 0))
    }

    pub(crate) fn transfer(self) -> Option<Hdr> {
        match (self.profile, self.compatibility) {
            _ if self.needs_reshaping() => Some(Hdr::Pq),
            (7, 6) | (8 | 10, 1) => Some(Hdr::Pq),
            (8 | 10, 4) => Some(Hdr::Hlg),
            _ => None,
        }
    }
}

impl VideoInfo {
    pub fn display_size(&self) -> (u32, u32) {
        let sar = if self.sar[0] > 0 && self.sar[1] > 0 {
            f64::from(self.sar[0]) / f64::from(self.sar[1])
        } else {
            1.0
        };
        let w = ((f64::from(self.width) * sar).round() as u32).max(2) & !1;
        let h = self.height.max(2) & !1;
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub fn codec_display(&self) -> String {
        format_codec_display(
            &self.codec,
            self.profile.as_deref(),
            self.level,
            Some(self.pix_fmt.as_str()),
        )
    }
}

fn is_ten_bit_pix_fmt(pix_fmt: Option<&str>) -> bool {
    let Some(f) = pix_fmt else {
        return false;
    };
    f.contains("10le") || f.contains("10be") || f.starts_with("p010")
}

pub fn format_codec_display(
    codec: &str,
    profile: Option<&str>,
    level: Option<i32>,
    pix_fmt: Option<&str>,
) -> String {
    let profile = profile.map(str::trim).filter(|p| !p.is_empty());
    let join = |base: &str, prof: Option<&str>, lvl: Option<String>| {
        let mut out = base.to_string();
        if let Some(p) = prof {
            out.push(' ');
            out.push_str(p);
        }
        if let Some(l) = lvl {
            out.push(' ');
            out.push_str(&l);
        }
        out
    };
    match codec.to_ascii_lowercase().as_str() {
        "h264" => {
            let lvl = level.and_then(|l| match l {
                9 => Some("L1b".to_string()),
                l if l > 0 => Some(format!("L{}.{}", l / 10, l % 10)),
                _ => None,
            });
            join("H.264", profile, lvl)
        }
        "hevc" | "h265" => {
            let lvl = level
                .filter(|&l| l > 0)
                .map(|l| format!("L{}.{}", l / 30, (l % 30) / 3));
            join("H.265", profile, lvl)
        }
        "prores" => match profile.map(str::to_ascii_lowercase).as_deref() {
            Some("proxy") => "Apple ProRes 422 Proxy".to_string(),
            Some("lt") => "Apple ProRes 422 LT".to_string(),
            Some("standard" | "422") => "Apple ProRes 422".to_string(),
            Some("hq") => "Apple ProRes 422 HQ".to_string(),
            Some("4444") => "Apple ProRes 4444".to_string(),
            Some("4444 xq" | "xq") => "Apple ProRes 4444 XQ".to_string(),
            Some(_) => format!("Apple ProRes {}", profile.unwrap_or_default()),
            None => "Apple ProRes".to_string(),
        },
        "dnxhd" | "dnxhr" => match profile {
            Some(p) if p.starts_with("Avid ") => p.to_string(),
            Some(p) if p.starts_with("DNx") => format!("Avid {p}"),
            Some(p) => format!("Avid DNxHR {p}"),
            None => "Avid DNxHD".to_string(),
        },
        "av1" => {
            let lvl = level
                .filter(|l| (0..=23).contains(l))
                .map(|l| format!("L{}.{}", (l >> 2) + 2, l & 3));
            let prof_owned = match (profile, is_ten_bit_pix_fmt(pix_fmt)) {
                (Some(p), true) if !p.ends_with("10") => Some(format!("{p} 10")),
                (Some(p), _) => Some(p.to_string()),
                (None, true) => Some("10".to_string()),
                (None, false) => None,
            };
            join("AV1", prof_owned.as_deref(), lvl)
        }
        "vp9" => {
            let lvl = level
                .filter(|&l| l > 0)
                .map(|l| format!("L{}.{}", l / 10, l % 10));
            join("VP9", profile, lvl)
        }
        "vp8" => "VP8".to_string(),
        "exr" => "EXR".to_string(),
        "tiff" => "TIFF".to_string(),
        "png" => "PNG".to_string(),
        "mjpeg" => "MJPEG".to_string(),
        "jpeg2000" => "JPEG 2000".to_string(),
        "dpx" => "DPX".to_string(),
        "braw" => "Blackmagic RAW".to_string(),
        "dng" => "CinemaDNG".to_string(),
        "mpeg2video" => join("MPEG-2", profile, None),
        "mpeg4" => join("MPEG-4", profile, None),
        "ffv1" => "FFV1".to_string(),
        "gif" => "GIF".to_string(),
        "webp" => "WebP".to_string(),
        _ => join(&codec.to_ascii_uppercase(), profile, None),
    }
}

/// Which field of an interlaced frame is shown first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FieldOrder {
    Top,
    Bottom,
}

/// High dynamic range transfer functions (ITU-R BT.2100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Hdr {
    /// Perceptual quantizer (SMPTE ST 2084): HDR10, Dolby Vision.
    Pq,
    /// Hybrid log-gamma (ARIB STD-B67): broadcast and phone HDR.
    Hlg,
}

/// What a media file says about itself, read from it again: its container
/// and every stream, with the tags they carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MediaDetails {
    /// The container's long name, such as `QuickTime / MOV`.
    pub format: String,
    /// Bits per second of the whole file, as the container says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// The container's tags, such as `creation_time`, `make`, `model` and
    /// `encoder`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    pub streams: Vec<StreamDetails>,
}

/// One stream of a media file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamDetails {
    /// Its index in the file, all kinds counted.
    pub index: u32,
    /// `video`, `audio`, `subtitle`, `data` or `attachment`.
    pub kind: String,
    pub codec: String,
    /// The codec's long name, such as `H.264 / AVC / MPEG-4 AVC / MPEG-4
    /// part 10`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub codec_name: String,
    /// The codec's profile, such as `High` or `Main 10`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The codec's level integer, left out when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// Pixel format, bits per component and chroma subsampling (`4:2:0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pix_fmt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<String>,
    /// Color tags as the stream states them: primaries, transfer, matrix
    /// and range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// The channel layout, such as `stereo` or `5.1(side)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_format: Option<String>,
    /// Its language tag, such as `eng`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInfo {
    /// Index among the file's audio streams (0 = first audio stream).
    pub index: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// The sound tracks that this stream gives. Left out when it gives one
    /// Mono, Stereo or Adaptive track.
    #[serde(default, skip_serializing_if = "StreamTracks::is_one")]
    pub tracks: StreamTracks,
    /// Raw timestamp of the first sample in seconds.
    pub first_pts: f64,
    pub duration: f64,
}

/// How the channels of an audio stream make the sound tracks of its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum StreamTracks {
    /// One track: Mono for one channel, Stereo for two, else Adaptive.
    #[default]
    #[serde(rename = "one")]
    One,
    /// A Mono track for each channel.
    #[serde(rename = "each")]
    Each,
    /// One 5.1 track, with the channels in the order of the stream.
    #[serde(rename = "5.1")]
    FiveOne,
    /// One 5.1 Film track. The channels of the stream are L, R, C, LFE, Ls
    /// and Rs, and the track takes them as L, C, R, Ls, Rs and LFE.
    #[serde(rename = "5.1_film")]
    FiveOneFilm,
}

impl StreamTracks {
    fn is_one(&self) -> bool {
        *self == Self::One
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundTrack {
    pub stream: u32,
    pub channels: Vec<u32>,
    pub format: TrackFormat,
}

impl MediaInfo {
    pub fn sound_tracks(&self) -> Vec<SoundTrack> {
        let mut out = Vec::new();
        for (k, a) in self.audio.iter().enumerate() {
            let stream = k as u32;
            let one = |format, channels| SoundTrack {
                stream,
                channels,
                format,
            };
            match a.tracks {
                StreamTracks::Each => out
                    .extend((0..u32::from(a.channels)).map(|ch| one(TrackFormat::Mono, vec![ch]))),
                StreamTracks::One => out.push(one(TrackFormat::of_stream(a.channels), Vec::new())),
                StreamTracks::FiveOne => out.push(one(TrackFormat::FiveOne, Vec::new())),
                StreamTracks::FiveOneFilm => {
                    out.push(one(TrackFormat::FiveOneFilm, vec![0, 2, 1, 4, 5, 3]))
                }
            }
        }
        out
    }

    pub fn stream_channels(&self, stream: u32) -> u16 {
        self.audio.get(stream as usize).map_or(0, |a| a.channels)
    }

    pub fn heard(&self, audio: &ClipAudio) -> Vec<u32> {
        if audio.channels.is_empty() {
            (0..u32::from(self.stream_channels(audio.stream).max(1))).collect()
        } else {
            audio.channels.clone()
        }
    }

    pub fn embedded(&self, stream: u32, channel: u32) -> u32 {
        let before: u32 = self.audio[..(stream as usize).min(self.audio.len())]
            .iter()
            .map(|a| u32::from(a.channels.max(1)))
            .sum();
        before + channel + 1
    }

    pub fn of_embedded(&self, n: u32) -> Option<(u32, u32)> {
        let mut left = n.checked_sub(1)?;
        for (k, a) in self.audio.iter().enumerate() {
            let c = u32::from(a.channels.max(1));
            if left < c {
                return Some((k as u32, left));
            }
            left -= c;
        }
        None
    }

    pub fn embedded_count(&self) -> u32 {
        self.audio
            .iter()
            .map(|a| u32::from(a.channels.max(1)))
            .sum()
    }

    pub fn sound_track_of(&self, stream: u32, channel: u32) -> Option<(usize, u32)> {
        self.sound_tracks().iter().enumerate().find_map(|(i, t)| {
            if t.stream != stream {
                return None;
            }
            if t.channels.is_empty() {
                return Some((i, channel));
            }
            t.channels
                .iter()
                .position(|&c| c == channel)
                .map(|k| (i, k as u32))
        })
    }

    pub fn of_sound_track(&self, track: usize, channel: u32) -> Option<(u32, u32)> {
        let t = self.sound_tracks().into_iter().nth(track)?;
        if t.channels.is_empty() {
            return Some((t.stream, channel));
        }
        t.channels.get(channel as usize).map(|&c| (t.stream, c))
    }
}

pub fn has_alpha(m: &Media) -> bool {
    m.info.video.as_ref().is_some_and(|v| v.alpha) && m.alpha_mode != AlphaMode::None
}

pub fn upscale_of(m: MediaUpscale, s: &Settings) -> Upscale {
    Upscale {
        on: m.on,
        sharpness: m.sharpness,
        upscaler: m.upscaler.upscaler().unwrap_or(s.upscaler.upscaler()),
    }
}

pub type Stream = (u32, Vec<u32>, Vec<u32>);

pub fn streams_of(info: &MediaInfo, channels: &[u32]) -> Vec<Stream> {
    let mut out: Vec<Stream> = Vec::new();
    for (slot, &ch) in channels.iter().enumerate() {
        let Some((stream, ch)) = info.of_embedded(ch + 1) else {
            continue;
        };
        match out.iter_mut().find(|s| s.0 == stream) {
            Some((_, channels, slots)) => {
                channels.push(ch);
                slots.push(slot as u32);
            }
            None => out.push((stream, vec![ch], vec![slot as u32])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_codec_display;

    #[test]
    fn codec_display_formats_profile_and_level() {
        assert_eq!(
            format_codec_display("h264", Some("High"), Some(40), Some("yuv420p")),
            "H.264 High L4.0"
        );
        assert_eq!(
            format_codec_display("h264", Some("Constrained Baseline"), Some(9), None),
            "H.264 Constrained Baseline L1b"
        );
        assert_eq!(
            format_codec_display("hevc", Some("Main 10"), Some(153), Some("yuv420p10le")),
            "H.265 Main 10 L5.1"
        );
        assert_eq!(
            format_codec_display("prores", Some("Standard"), None, None),
            "Apple ProRes 422"
        );
        assert_eq!(
            format_codec_display("prores", Some("HQ"), None, None),
            "Apple ProRes 422 HQ"
        );
        assert_eq!(
            format_codec_display("prores", Some("4444 XQ"), None, None),
            "Apple ProRes 4444 XQ"
        );
        assert_eq!(
            format_codec_display("dnxhd", Some("DNxHR HQX"), None, None),
            "Avid DNxHR HQX"
        );
        assert_eq!(
            format_codec_display("av1", Some("Main"), Some(9), Some("yuv420p10le")),
            "AV1 Main 10 L4.1"
        );
        assert_eq!(
            format_codec_display("av1", Some("Main"), Some(8), Some("yuv420p")),
            "AV1 Main L4.0"
        );
        assert_eq!(format_codec_display("exr", None, None, None), "EXR");
        assert_eq!(
            format_codec_display("braw", None, None, None),
            "Blackmagic RAW"
        );
    }
}
