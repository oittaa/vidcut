use std::borrow::Cow;
use std::ops::{BitAnd, BitOr, BitOrAssign, Range};
use std::sync::{Arc, LazyLock};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shared::Shared;

use super::*;

static NO_SPEED: Option<Speed> = None;
static EMPTY_OPT_STR: LazyLock<Shared<Option<String>>> = LazyLock::new(|| Shared::new(None));

pub fn empty_opt_str() -> Shared<Option<String>> {
    EMPTY_OPT_STR.clone()
}

fn is_none_ref<T>(v: &&Option<T>) -> bool {
    v.is_none()
}

fn is_empty_vec<T>(v: &&Vec<T>) -> bool {
    v.is_empty()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColMask(pub u8);

impl ColMask {
    pub const NONE: Self = Self(0);
    pub const SLOTS: Self = Self(1 << 0);
    pub const CORE: Self = Self(1 << 1);
    pub const FLAGS: Self = Self(1 << 2);
    pub const LABELS: Self = Self(1 << 3);
    pub const PICTURE: Self = Self(1 << 4);
    pub const SOUND: Self = Self(1 << 5);
    pub const EXTRAS: Self = Self(1 << 6);
    pub const ALL: Self = Self(0x7F);

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub fn is_subset(self, other: Self) -> bool {
        other.contains(self)
    }

    pub fn bits(self) -> u8 {
        self.0
    }
}

impl BitOr for ColMask {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for ColMask {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for ColMask {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ClipCore {
    pub id: String,
    pub media: String,
    pub duration: i64,
    pub source_in: i64,
    pub phase: f64,
    pub video: bool,
    pub adjustment: bool,
    pub compound: Option<String>,
    pub angle: Option<u32>,
    pub link: Option<u32>,
    pub linked_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipFlags {
    pub enabled: bool,
    pub rendered: bool,
    pub retime: ClipRetime,
    pub render_cache: ClipCache,
    pub grade_modified: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipLabels {
    pub name: Shared<Option<String>>,
    pub color: Shared<Option<String>>,
    pub color_group: Shared<Option<String>>,
}

impl Default for ClipLabels {
    fn default() -> Self {
        Self {
            name: EMPTY_OPT_STR.clone(),
            color: EMPTY_OPT_STR.clone(),
            color_group: EMPTY_OPT_STR.clone(),
        }
    }
}

impl ClipLabels {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.color.is_none() && self.color_group.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipSound {
    pub audio: Option<ClipAudio>,
    pub sound_channels: Vec<u32>,
}

impl ClipSound {
    pub fn is_empty(&self) -> bool {
        self.audio.is_none() && self.sound_channels.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipExtras {
    pub effects: Option<Effects>,
    pub generator: Option<Generator>,
    pub title: Option<Title>,
    pub speed: Option<Speed>,
    pub versions: Option<GradeVersions>,
    pub takes: Option<Takes>,
    pub camera_raw: Option<crate::camera_raw::ClipCameraRaw>,
    pub markers: Vec<Marker>,
}

impl ClipExtras {
    pub fn is_empty(&self) -> bool {
        self.effects.is_none()
            && self.generator.is_none()
            && self.title.is_none()
            && self.speed.is_none()
            && self.versions.is_none()
            && self.takes.is_none()
            && self.camera_raw.is_none()
            && self.markers.is_empty()
    }
}

pub(super) fn split_clip(
    c: Clip,
) -> (
    i64,
    ClipCore,
    ClipFlags,
    ClipLabels,
    Option<Shared<Picture>>,
    ClipSound,
    ClipExtras,
) {
    let opt = |v: Option<String>| match v {
        None => EMPTY_OPT_STR.clone(),
        some => Shared::new(some),
    };
    (
        c.start,
        ClipCore {
            id: c.id,
            media: c.media,
            duration: c.duration,
            source_in: c.source_in,
            phase: c.phase,
            video: c.video,
            adjustment: c.adjustment,
            compound: c.compound,
            angle: c.angle,
            link: c.link,
            linked_at: c.linked_at,
        },
        ClipFlags {
            enabled: c.enabled,
            rendered: c.rendered,
            retime: c.retime,
            render_cache: c.render_cache,
            grade_modified: c.grade_modified,
        },
        ClipLabels {
            name: opt(c.name),
            color: opt(c.color),
            color_group: opt(c.color_group),
        },
        c.picture,
        ClipSound {
            audio: c.audio,
            sound_channels: c.sound_channels,
        },
        ClipExtras {
            effects: c.effects,
            generator: c.generator,
            title: c.title,
            speed: c.speed,
            versions: c.versions,
            takes: c.takes,
            camera_raw: c.camera_raw,
            markers: c.markers,
        },
    )
}

pub(super) fn assemble_clip(
    start: i64,
    core: ClipCore,
    flags: ClipFlags,
    labels: ClipLabels,
    picture: Option<Shared<Picture>>,
    sound: ClipSound,
    extras: ClipExtras,
) -> Clip {
    Clip {
        id: core.id,
        media: core.media,
        start,
        duration: core.duration,
        source_in: core.source_in,
        phase: core.phase,
        video: core.video,
        audio: sound.audio,
        enabled: flags.enabled,
        name: (*labels.name).clone(),
        effects: extras.effects,
        generator: extras.generator,
        title: extras.title,
        adjustment: core.adjustment,
        picture,
        compound: core.compound,
        speed: extras.speed,
        retime: flags.retime,
        color: (*labels.color).clone(),
        render_cache: flags.render_cache,
        link: core.link,
        linked_at: core.linked_at,
        color_group: (*labels.color_group).clone(),
        angle: core.angle,
        versions: extras.versions,
        takes: extras.takes,
        camera_raw: extras.camera_raw,
        rendered: flags.rendered,
        grade_modified: flags.grade_modified,
        sound_channels: sound.sound_channels,
        markers: extras.markers,
    }
}

pub(super) fn view_parts<'a>(
    start: i64,
    core: &'a ClipCore,
    flags: &ClipFlags,
    labels: &'a ClipLabels,
    picture: &'a Option<Shared<Picture>>,
    sound: &'a ClipSound,
    extras: &'a ClipExtras,
) -> ClipRef<'a> {
    ClipRef {
        id: &core.id,
        media: &core.media,
        start,
        duration: core.duration,
        source_in: core.source_in,
        phase: core.phase,
        video: core.video,
        audio: &sound.audio,
        enabled: flags.enabled,
        name: &labels.name,
        effects: &extras.effects,
        generator: &extras.generator,
        title: &extras.title,
        adjustment: core.adjustment,
        picture,
        compound: &core.compound,
        speed: &extras.speed,
        retime: flags.retime,
        color: &labels.color,
        render_cache: flags.render_cache,
        link: core.link,
        linked_at: core.linked_at,
        color_group: &labels.color_group,
        angle: core.angle,
        versions: &extras.versions,
        takes: &extras.takes,
        camera_raw: &extras.camera_raw,
        rendered: flags.rendered,
        grade_modified: flags.grade_modified,
        sound_channels: &sound.sound_channels,
        markers: &extras.markers,
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ClipRef<'a> {
    pub id: &'a String,
    pub media: &'a String,
    pub start: i64,
    pub duration: i64,
    pub source_in: i64,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub phase: f64,
    pub video: bool,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub audio: &'a Option<ClipAudio>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub name: &'a Option<String>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub effects: &'a Option<Effects>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub generator: &'a Option<Generator>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub title: &'a Option<Title>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub picture: &'a Option<Shared<Picture>>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub compound: &'a Option<String>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub speed: &'a Option<Speed>,
    #[serde(skip_serializing_if = "ClipRetime::is_project")]
    pub retime: ClipRetime,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub color: &'a Option<String>,
    #[serde(skip_serializing_if = "ClipCache::is_auto")]
    pub render_cache: ClipCache,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_at: Option<i64>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub color_group: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub versions: &'a Option<GradeVersions>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub takes: &'a Option<Takes>,
    #[serde(skip_serializing_if = "is_none_ref")]
    pub camera_raw: &'a Option<crate::camera_raw::ClipCameraRaw>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rendered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade_modified: Option<u64>,
    #[serde(skip_serializing_if = "is_empty_vec")]
    pub sound_channels: &'a Vec<u32>,
    #[serde(skip_serializing_if = "is_empty_vec")]
    pub markers: &'a Vec<Marker>,
}

impl<'a> From<&'a Clip> for ClipRef<'a> {
    fn from(c: &'a Clip) -> Self {
        c.as_ref()
    }
}

impl<'a> From<&'a mut Clip> for ClipRef<'a> {
    fn from(c: &'a mut Clip) -> Self {
        c.as_ref()
    }
}

impl PartialEq for ClipRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.same_but_start(*other)
    }
}

impl PartialEq<Clip> for ClipRef<'_> {
    fn eq(&self, other: &Clip) -> bool {
        *self == other.as_ref()
    }
}

impl PartialEq<ClipRef<'_>> for Clip {
    fn eq(&self, other: &ClipRef<'_>) -> bool {
        self.as_ref() == *other
    }
}

/// A clip on the timeline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    /// `c<N>`, never reused.
    pub id: String,
    /// Media id.
    pub media: String,
    /// First timeline frame.
    pub start: i64,
    /// Length in frames.
    pub duration: i64,
    /// Source position of the clip's first frame, in project frames from the
    /// media's first video frame.
    pub source_in: i64,
    /// The part of a project frame from `source_in` to the exact source
    /// position of the clip's first frame, from 0 up to 1. A clip that starts
    /// on a frame of media at another frame rate has one. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub phase: f64,
    /// Whether the clip shows video: true on a video track, false on an
    /// audio track.
    pub video: bool,
    /// The sound of a clip on an audio track. A clip on a video track has
    /// none: its sound is a linked clip on an audio track. Left out on a
    /// clip with no sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<ClipAudio>,
    /// Disabled clips are kept but not shown (the D key).
    pub enabled: bool,
    /// Its own name. Left out, it shows the name of its compound clip or of
    /// its media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Effects on its picture, carried from another editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// A generator: a picture made with no file. It has no
    /// media (`media` is empty) and no audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<Generator>,
    /// A title (decision D65): its text drawn on a clear picture of the
    /// timeline's size, on a video track. Its `picture` places that picture
    /// over the tracks below it. It has no media (`media` is empty) and no
    /// audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Title>,
    /// An adjustment clip: it has no media and no sound, and applies its
    /// own picture settings, effects, composition and grade to the tracks
    /// below it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// Where its picture goes over the frame: moved, zoomed, turned,
    /// flipped and cropped. Left out, it fills the frame as it always has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Shared<Picture>>,
    /// The id of a compound clip definition in [`Project::compounds`], or of
    /// a timeline (`t<N>`) for a nested timeline. It is a block with no
    /// media. On an audio track it stands for the sound of what it holds:
    /// `video` is false, and `audio` holds the gain, pan and fades.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// Its speed, when not 100% forward: one speed, or sections between
    /// speed keyframes (decision D48). The clip plays and edits at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// How it makes a frame that falls between two of its source frames:
    /// at a speed change, or where its media's frame rate isn't the
    /// timeline's. Left out at `project`, the Retime Process of the project.
    #[serde(default, skip_serializing_if = "ClipRetime::is_project")]
    pub retime: ClipRetime,
    /// Its own Clip Color (spec §3). Without one it shows its media's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its Render Cache: `on` renders it in both modes. `off` keeps its
    /// slow media and AI Upscale out of both. Left out at `auto`.
    #[serde(default, skip_serializing_if = "ClipCache::is_auto")]
    pub render_cache: ClipCache,
    /// Its link group: the clips with the same number act as one clip in
    /// an edit, as the picture and the sound of one clip. Each clip of a
    /// group moves and trims by the same frames, so a J or L cut stays.
    /// Left out when the clip has no link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    /// The frame where its source started on the timeline (`start` minus
    /// `source_in`) when `clip.link` linked it. The sync offset to the
    /// other clips of the group counts from it. Left out when `clip.link`
    /// did not make the group: then only clips of the same media have an
    /// offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_at: Option<i64>,
    /// The id of its color group (`cg1`). Left out when it is in none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_group: Option<String>,
    /// The angle of its multicam clip that it shows, from 1: the video
    /// track `V<angle>` of the multicam clip for a clip on a video track,
    /// else its audio track `A<angle>`. Left out on a clip that is not of a
    /// multicam clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
    /// The versions of its grade. Left out while it has one version with no
    /// name and no flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<GradeVersions>,
    /// Its takes: it is a take selector, and it shows the take in use. Left
    /// out on a clip that is not a take selector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<Takes>,
    /// Per-clip Camera Raw decode settings. Left out while it follows the
    /// project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_raw: Option<crate::camera_raw::ClipCameraRaw>,
    /// Rendered by an Individual Clips export since its last grade change.
    /// Left out while unrendered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rendered: bool,
    /// When its grade last changed, in milliseconds since 1970 UTC. Left
    /// out before its first grade change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade_modified: Option<u64>,
    /// Embedded 0-based channels that a multicam clip plays on this audio
    /// track. Left out for other clips or when all channels of its angle play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sound_channels: Vec<u32>,
    /// Clip markers on this clip, in project frames from its source start.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
}

/// The takes of a take selector. The clip shows the take in use, with the
/// settings, grade and effects of the clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Takes {
    /// The takes, in the order they were added. The clip it was made from
    /// is take 1.
    pub list: Vec<Take>,
    /// The number of the take in use, from 1.
    pub current: usize,
    /// Ripple Take: the clip is as long as the take in use, and the clips
    /// after it move. Off, the clip is as long as the take in use up to
    /// `length`, and a shorter take leaves a gap. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ripple: bool,
    /// The length of the take selector in frames: the longest that a take
    /// shows with Ripple Take off. A trim of the clip with Ripple Take off
    /// sets it.
    pub length: i64,
    /// The source position after the last frame of the take in use, as
    /// `source_in` of the clip.
    pub out: i64,
    /// The length of the clip after the last take request, in frames. A
    /// clip of another length was trimmed since then.
    pub shown: i64,
}

impl Takes {
    pub fn frames<'a>(&self, c: impl Into<ClipRef<'a>>) -> i64 {
        let c = c.into();
        self.out.max(c.source_in + c.duration) - c.source_in
    }
}

/// A take of a take selector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Take {
    /// Its frames. Left out on the take in use: its frames are the frames
    /// of the clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TakeSource>,
}

/// The frames of a take that is not in use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TakeSource {
    /// Media id. Left out for a compound clip.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media: String,
    /// The id of a compound clip. Left out for media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// Source position of its first frame, as `source_in` of a clip.
    pub source_in: i64,
    /// As `phase` of a clip. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub phase: f64,
    /// Its length in frames: all of it, also where the take selector shows
    /// less.
    pub duration: i64,
    /// An adjustment clip. Left out for other clips.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// The angle of a multicam clip. Left out for other clips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
}

impl TakeSource {
    pub fn of<'a>(c: impl Into<ClipRef<'a>>, duration: i64) -> Self {
        let c = c.into();
        Self {
            media: c.media.clone(),
            compound: c.compound.clone(),
            source_in: c.source_in,
            phase: c.phase,
            duration,
            adjustment: c.adjustment,
            angle: c.angle,
        }
    }

    pub fn put(self, c: &mut Clip) {
        c.media = self.media;
        c.compound = self.compound;
        c.source_in = self.source_in;
        c.phase = self.phase;
        c.adjustment = self.adjustment;
        c.angle = self.angle;
    }
}

/// The versions of the grade of a clip. The clip uses one of its local
/// versions or one of the remote versions of its media.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeVersions {
    /// The local versions, the default version first. While the clip uses a
    /// local version, there is one at least.
    pub local: Vec<GradeVersion>,
    /// The number of the version in use, from 1.
    pub current: usize,
    /// The version in use is a remote version of the media of the clip.
    /// Left out while it is a local version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote: bool,
}

/// A kind of grade version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    /// A version of one clip.
    Local,
    /// A version of a media item, which its clips share.
    Remote,
}

impl GradeVersions {
    pub(crate) fn grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        self.local.iter_mut().filter_map(|v| v.grade.as_mut())
    }
}

/// A version of the grade of a clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeVersion {
    /// The name. Left out with no name: the version shows `Version` and its
    /// number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The grade. Left out at its usual value. The local version in use
    /// also leaves it out: its grade is the grade of the picture of the
    /// clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// Render Disabled: Commercial Workflow leaves this version out. Left
    /// out while off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_disabled: bool,
    /// Enable Flat Pass: with `video.flat_pass` `clip`, a clip renders with
    /// no grade while it uses this version. Left out while off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flat_pass: bool,
}

impl GradeVersion {
    pub fn shown(&self, number: usize) -> String {
        match self.name.is_empty() {
            true => format!("Version {number}"),
            false => self.name.clone(),
        }
    }
}

/// The motion path of a pattern of a tracker: where its thing is on the
/// frames of the clip's file. A path that `motion.track` made holds its
/// place: before its first sample and after its last, the area is where that
/// sample puts it. Another path lasts from its first sample to its last:
/// before and after them it has no area. Between two samples the area moves
/// in a straight line, or along its `bends` at an even speed.
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct MotionPath {
    /// The kind of thing that `motion.find` found for this path. Left out on
    /// a path that it did not make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// On, `motion.track` made this path. It then holds its first and its
    /// last place. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tracked: bool,
    /// The area on frames of the file: at least one sample, one for a
    /// frame, in the order of the frames.
    pub samples: Arc<Vec<PathSample>>,
    /// The parts of the path that `motion.track` found, each its first and
    /// its last frame of the file, in the order of the frames. Each frame in
    /// them is a point of the path, and each end has a sample. Left out when
    /// it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<[i64; 2]>,
    /// Points with no frame in the gaps between the points of the path, in
    /// the order of the path. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bends: Vec<PathBend>,
}

impl PartialEq for MotionPath {
    fn eq(&self, other: &Self) -> bool {
        self.subject == other.subject
            && self.tracked == other.tracked
            && (Arc::ptr_eq(&self.samples, &other.samples) || self.samples == other.samples)
            && self.tracks == other.tracks
            && self.bends == other.bends
    }
}

impl std::fmt::Debug for MotionPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MotionPath")
            .field("subject", &self.subject)
            .field("tracked", &self.tracked)
            .field("samples", &self.samples.len())
            .field("tracks", &self.tracks.len())
            .field("bends", &self.bends.len())
            .field("digest", &self.digest())
            .finish()
    }
}

impl MotionPath {
    fn digest(&self) -> u64 {
        let samples = self.samples.iter().flat_map(|s| {
            let [x, y] = s.center;
            let [w, h] = s.size;
            [s.frame as f64, x, y, w, h, s.rotation]
        });
        let tracks = self.tracks.iter().flatten().map(|&f| f as f64);
        let bends = (self.bends.iter())
            .flat_map(|b| [b.after as f64, b.before as f64, b.center[0], b.center[1]]);
        crate::motion::numbers_digest(samples.chain(tracks).chain(bends))
    }
}

/// A tracked motion path on a clip that a title, an overlay clip, an effect
/// mask or a grade window follows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathFollow {
    /// Off, the follow stays and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The id of the clip whose tracker holds the path.
    pub clip: String,
    /// The name of the Tracker node in that clip's composition.
    pub node: String,
    /// The number of the pattern in the tracker, from 1.
    pub pattern: u32,
    /// Follow the center of the path across and down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub position: bool,
    /// Follow the change of size of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scale: bool,
    /// Follow the change of rotation of the box of the path from `reference`.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rotation: bool,
    /// Move from the path's position on `reference` instead of pinning the
    /// middle to the path. Usual: off on a clip, title or effect mask, on on a
    /// grade window.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
    /// Shift from the followed position, `[x, y]` as fractions of the timeline
    /// frame, Y down. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub offset: [f64; 2],
    /// Timeline frame where `scale`, `rotation` and `relative` position match
    /// the follower's own values. Left out, the follower's first frame (or the
    /// path's first frame on a timeline grade).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<i64>,
}

impl PathFollow {
    pub fn new(clip: String, node: String, pattern: u32) -> Self {
        Self {
            on: true,
            clip,
            node,
            pattern,
            position: true,
            offset: [0.0, 0.0],
            ..Self::default()
        }
    }

    pub fn active(&self) -> bool {
        self.on && (self.position || self.scale || self.rotation || self.offset != [0.0, 0.0])
    }
}

/// The ways that `motion.track` goes from its first frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackWay {
    /// Forward, then backward from the same frame.
    #[default]
    Both,
    /// Only forward.
    Forward,
    /// Only backward.
    Backward,
}

impl TrackWay {
    pub fn backward(self) -> bool {
        self != Self::Forward
    }

    pub fn forward(self) -> bool {
        self != Self::Backward
    }
}

/// A kind of move that a track of a window finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowFind {
    /// The move to the left and to the right.
    Pan,
    /// The move up and down.
    Tilt,
    /// The change of size.
    Zoom,
    /// The turn.
    Rotate,
    /// The change of perspective of a plane that turns in depth.
    Perspective,
}

impl WindowFind {
    pub const ALL: [Self; 5] = [
        Self::Pan,
        Self::Tilt,
        Self::Zoom,
        Self::Rotate,
        Self::Perspective,
    ];
}

/// A kind of thing that `motion.find` finds in a picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// The faces of people. A small neural network (YuNet) on the CPU finds
    /// them. Its file (233 kB) downloads at its first use. The `slow` model
    /// is a larger network on the GPU.
    #[default]
    Face,
    /// Lines of text: signs, captions, documents and screens. A small
    /// neural network (PP-OCRv5) on the CPU finds them. Its file (4.8 MB)
    /// downloads at its first use.
    Text,
    /// People. The area of a person is the box around all of the person
    /// that shows. A neural network (YOLOX-S) on the CPU finds them. Its
    /// file (35.9 MB) downloads at its first use.
    Person,
    /// Vehicles: bicycles, cars, motorcycles, buses, trains and trucks. The
    /// neural network of `person` finds them, from the same file.
    Vehicle,
}

impl Subject {
    pub const ALL: [Self; 4] = [Self::Face, Self::Text, Self::Person, Self::Vehicle];

    pub fn name(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Text => "text",
            Self::Person => "person",
            Self::Vehicle => "vehicle",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Text => "Text",
            Self::Person => "Person",
            Self::Vehicle => "Vehicle",
        }
    }

    pub fn many(self) -> &'static str {
        match self {
            Self::Face => "Faces",
            Self::Text => "Text",
            Self::Person => "People",
            Self::Vehicle => "Vehicles",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// The neural network that `motion.find` uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindModel {
    /// The small network of the subject, on the CPU.
    #[default]
    Fast,
    /// For `face` only: a larger network (RetinaFace with a ResNet-34) on
    /// the GPU. Its file (88.5 MB) downloads at its first use.
    Slow,
}

impl FindModel {
    pub const ALL: [Self; 2] = [Self::Fast, Self::Slow];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Slow => "slow",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Slow => "Slow",
        }
    }

    pub fn finds(self, subject: Subject) -> bool {
        self == Self::Fast || subject == Subject::Face
    }

    pub fn for_subject(self, subject: Subject) -> Self {
        if self.finds(subject) {
            self
        } else {
            Self::Fast
        }
    }
}

/// A point of a motion path with no frame, in a gap between two points of
/// the path. The points are the samples and the frames that a track found.
/// The middle of the area on the frames of the
/// gap goes at an even speed along the lines from the first sample through
/// the bends of the gap to the second sample. The size and the turn of the
/// area change in a straight line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathBend {
    /// The frame of the sample at the start of the gap.
    pub after: i64,
    /// The frame of the sample at the end of the gap.
    pub before: i64,
    /// The point, `[x, y]` as fractions of the source picture from its top
    /// left, each from -10 to 10.
    pub center: [f64; 2],
}

/// The area of a motion path on one frame of the clip's file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PathSample {
    /// The frame of the file, at the frame rate of the file. It counts from
    /// the frame where a clip's `source_in` counts from. When the file has
    /// the frame rate of the timeline, it is the source frame.
    pub frame: i64,
    /// The middle of the area, `[x, y]` as fractions of the source picture
    /// from its top left, each from -10 to 10.
    pub center: [f64; 2],
    /// The width and the height of the area, as fractions of the source
    /// picture, each from 0 to 10. A point has no size: `[0, 0]`.
    pub size: [f64; 2],
    /// Degrees the area is turned counterclockwise, from -100000 to 100000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Kept(Arc<serde_json::Value>);

impl Kept {
    pub fn make_mut(&mut self) -> &mut serde_json::Value {
        Arc::make_mut(&mut self.0)
    }

    pub(crate) fn into_value(self) -> serde_json::Value {
        Arc::try_unwrap(self.0).unwrap_or_else(|shared| (*shared).clone())
    }
}

impl std::ops::Deref for Kept {
    type Target = serde_json::Value;
    fn deref(&self) -> &serde_json::Value {
        &self.0
    }
}

impl From<serde_json::Value> for Kept {
    fn from(v: serde_json::Value) -> Self {
        Self(Arc::new(v))
    }
}

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl Serialize for Kept {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Kept {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::Value::deserialize(d).map(Self::from)
    }
}

impl JsonSchema for Kept {
    fn inline_schema() -> bool {
        serde_json::Value::inline_schema()
    }
    fn schema_name() -> Cow<'static, str> {
        serde_json::Value::schema_name()
    }
    fn schema_id() -> Cow<'static, str> {
        serde_json::Value::schema_id()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        serde_json::Value::json_schema(generator)
    }
}

/// Retime Process: how a clip makes a frame that falls between two of its
/// source frames.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Retime {
    /// The source frame that the frame falls in.
    #[default]
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// A neural network (RIFE 4.25) on the GPU makes the frame from the
    /// motion between the two source frames. Its weights (25 MB) download at
    /// their first use.
    AiFast,
    /// A larger neural network (EMA-VFI) on the GPU, as AI Fast: slower, and
    /// nearer to the real frames. Its weights (264 MB) download at their
    /// first use.
    AiSlow,
    /// The frame rate conversion of macOS (VideoToolbox) makes the frame
    /// from the motion between the two source frames. It is on macOS only,
    /// where the app calls it AI, and where AI Fast and AI Slow are off.
    Macos,
}

impl Retime {
    pub const ALL: [Retime; 5] = [
        Retime::Nearest,
        Retime::FrameBlend,
        Retime::AiFast,
        Retime::AiSlow,
        Retime::Macos,
    ];

    pub fn is_nearest(&self) -> bool {
        *self == Retime::Nearest
    }

    pub fn ai(&self) -> bool {
        matches!(self, Retime::AiFast | Retime::AiSlow | Retime::Macos)
    }

    #[cfg(target_os = "macos")]
    pub fn ai_here() -> Self {
        Retime::Macos
    }

    #[cfg(not(target_os = "macos"))]
    pub fn ai_here() -> Self {
        Retime::AiFast
    }

    pub fn title(&self) -> &'static str {
        match self {
            Retime::Nearest => "Nearest",
            Retime::FrameBlend => "Frame Blend",
            Retime::AiFast => "AI Fast",
            Retime::AiSlow => "AI Slow",
            Retime::Macos => "AI",
        }
    }

    pub fn model_name(self) -> &'static str {
        match self {
            Self::AiFast => "AI Fast (RIFE 4.25)",
            Self::AiSlow => "AI Slow (EMA-VFI)",
            Self::Macos => "AI (macOS frame rate conversion)",
            Self::Nearest | Self::FrameBlend => self.title(),
        }
    }
}

/// A clip's Retime Process: the project's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipRetime {
    /// The Retime Process of the project settings.
    #[default]
    Project,
    /// The source frame that the frame falls in.
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// RIFE 4.25 on the GPU: off on macOS.
    AiFast,
    /// EMA-VFI on the GPU: off on macOS.
    AiSlow,
    /// The frame rate conversion of macOS: on macOS only.
    Macos,
}

impl ClipRetime {
    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn process(self) -> Option<Retime> {
        match self {
            Self::Project => None,
            Self::Nearest => Some(Retime::Nearest),
            Self::FrameBlend => Some(Retime::FrameBlend),
            Self::AiFast => Some(Retime::AiFast),
            Self::AiSlow => Some(Retime::AiSlow),
            Self::Macos => Some(Retime::Macos),
        }
    }

    pub fn title(&self) -> &'static str {
        self.process().map_or("Project Settings", |r| r.title())
    }
}

/// The project's Retime Process, for the clips that follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRetime {
    /// The AI of the computer that plays or exports for slow motion: the
    /// frame rate conversion of macOS on macOS, AI Fast elsewhere. Nearest
    /// for the rest: other speeds and other frame rates.
    #[default]
    Auto,
    /// The source frame that the frame falls in.
    Nearest,
    /// The two source frames around it, mixed by how near each is.
    FrameBlend,
    /// RIFE 4.25 on the GPU: off on macOS.
    AiFast,
    /// EMA-VFI on the GPU: off on macOS.
    AiSlow,
    /// The frame rate conversion of macOS: on macOS only.
    Macos,
}

impl ProjectRetime {
    pub(crate) fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub(crate) fn process(self) -> Option<Retime> {
        match self {
            Self::Auto => None,
            Self::Nearest => Some(Retime::Nearest),
            Self::FrameBlend => Some(Retime::FrameBlend),
            Self::AiFast => Some(Retime::AiFast),
            Self::AiSlow => Some(Retime::AiSlow),
            Self::Macos => Some(Retime::Macos),
        }
    }

    pub fn title(&self) -> &'static str {
        self.process().map_or("Auto", |r| r.title())
    }
}

/// How a picture of another size than the frame goes into the frame. Each
/// way keeps the middle of the picture on the middle of the frame, and
/// rounds no size or place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// At its own size: one pixel of its media on one pixel of the frame.
    /// A smaller picture leaves bars around it, and a larger one is cut.
    Crop,
    /// As large as fits in the frame, the same on both axes. A picture of
    /// another shape leaves bars.
    #[default]
    Fit,
    /// As small as covers the frame, the same on both axes. A picture of
    /// another shape is cut.
    Fill,
    /// The width of the frame across and its height down.
    Stretch,
}

impl Scaling {
    pub(crate) fn is_fit(&self) -> bool {
        *self == Self::Fit
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Crop => "Center Crop with No Resizing",
            Self::Fit => "Scale Entire Image to Fit",
            Self::Fill => "Scale Full Frame with Crop",
            Self::Stretch => "Stretch Frame to All Corners",
        }
    }
}

/// A clip's scaling: the timeline's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipScaling {
    /// The scaling of the timeline settings.
    #[default]
    Project,
    Crop,
    Fit,
    Fill,
    Stretch,
}

impl ClipScaling {
    pub const ALL: [Self; 5] = [
        Self::Project,
        Self::Crop,
        Self::Fit,
        Self::Fill,
        Self::Stretch,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn own(self) -> Option<Scaling> {
        match self {
            Self::Project => None,
            Self::Crop => Some(Scaling::Crop),
            Self::Fit => Some(Scaling::Fit),
            Self::Fill => Some(Scaling::Fill),
            Self::Stretch => Some(Scaling::Stretch),
        }
    }

    pub fn or(self, timeline: Scaling) -> Scaling {
        self.own().unwrap_or(timeline)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Project Settings",
            Self::Crop => "Crop",
            Self::Fit => "Fit",
            Self::Fill => "Fill",
            Self::Stretch => "Stretch",
        }
    }
}

/// The resampling filter used when scaling, rotating or shifting a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResizeFilter {
    /// Sixteen-tap Hann-windowed sinc interpolated at half pixels.
    #[default]
    Sharper,
    /// Mitchell-Netravali cubic filter (B=1/3, C=1/3).
    Smoother,
    /// Catmull-Rom cubic filter (B=0, C=1/2).
    Bicubic,
    /// Linear triangle filter.
    Bilinear,
    /// Box averaging filter.
    Box,
    /// Three-lobe Lanczos filter.
    Lanczos,
    /// Mitchell-Netravali cubic filter (B=1/3, C=1/3).
    Mitchell,
    /// Nearest-neighbor box filter.
    NearestNeighbor,
    /// Quadratic B-spline filter.
    Quadratic,
    /// Four-lobe Hann-windowed sinc filter.
    Sinc,
}

impl ResizeFilter {
    pub const ALL: [Self; 10] = [
        Self::Sharper,
        Self::Smoother,
        Self::Bicubic,
        Self::Bilinear,
        Self::Box,
        Self::Lanczos,
        Self::Mitchell,
        Self::NearestNeighbor,
        Self::Quadratic,
        Self::Sinc,
    ];

    pub fn is_sharper(&self) -> bool {
        *self == Self::Sharper
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sharper => "Sharper",
            Self::Smoother => "Smoother",
            Self::Bicubic => "Bicubic",
            Self::Bilinear => "Bilinear",
            Self::Box => "Box",
            Self::Lanczos => "Lanczos",
            Self::Mitchell => "Mitchell",
            Self::NearestNeighbor => "Nearest Neighbor",
            Self::Quadratic => "Quadratic",
            Self::Sinc => "Sinc",
        }
    }
}

/// A clip's resize filter: the timeline's, or one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipResizeFilter {
    /// The resize filter of the timeline settings.
    #[default]
    Project,
    Sharper,
    Smoother,
    Bicubic,
    Bilinear,
    Box,
    Lanczos,
    Mitchell,
    NearestNeighbor,
    Quadratic,
    Sinc,
}

impl ClipResizeFilter {
    pub const ALL: [Self; 11] = [
        Self::Project,
        Self::Sharper,
        Self::Smoother,
        Self::Bicubic,
        Self::Bilinear,
        Self::Box,
        Self::Lanczos,
        Self::Mitchell,
        Self::NearestNeighbor,
        Self::Quadratic,
        Self::Sinc,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn own(self) -> Option<ResizeFilter> {
        match self {
            Self::Project => None,
            Self::Sharper => Some(ResizeFilter::Sharper),
            Self::Smoother => Some(ResizeFilter::Smoother),
            Self::Bicubic => Some(ResizeFilter::Bicubic),
            Self::Bilinear => Some(ResizeFilter::Bilinear),
            Self::Box => Some(ResizeFilter::Box),
            Self::Lanczos => Some(ResizeFilter::Lanczos),
            Self::Mitchell => Some(ResizeFilter::Mitchell),
            Self::NearestNeighbor => Some(ResizeFilter::NearestNeighbor),
            Self::Quadratic => Some(ResizeFilter::Quadratic),
            Self::Sinc => Some(ResizeFilter::Sinc),
        }
    }

    pub fn or(self, timeline: ResizeFilter) -> ResizeFilter {
        self.own().unwrap_or(timeline)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Project Settings",
            _ => self.own().map_or("Project Settings", ResizeFilter::title),
        }
    }
}

/// A clip's speed (decision D48): sections that each play at one speed,
/// on the clip's retimed source. A speed keyframe starts each section
/// after the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Speed {
    /// The sections in order. A speed keyframe starts each one after the
    /// first.
    /// The first also covers the frames before it, and the last the frames
    /// after it.
    pub sections: Arc<[Section]>,
    /// Frames of the retimed source before the clip's first frame: the
    /// parts a split or trim leaves show the frames they showed.
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub skip: i64,
    /// The OTIO time effect as read from another editor's file, written back
    /// while the clip keeps the speed that it gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Kept>,
}

/// A section of a clip's speed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    /// Its first frame on the retimed source.
    pub at: i64,
    /// The source position there, in source frames from the section list's
    /// source 0.
    pub from: f64,
    /// Source frames for each frame: 2.0 twice as fast, 0.5 half, -1.0
    /// backward, 0 a freeze frame.
    pub speed: f64,
    /// The ease of the speed keyframe at `at`: the frames before and after
    /// it in which the speed changes on a curve. Left out, the speed
    /// changes at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<[f64; 2]>,
}

impl Speed {
    pub const RANGE: std::ops::RangeInclusive<f64> = 0.0001..=1000.0;

    pub fn freezes(speed: f64) -> bool {
        (0.0..*Self::RANGE.start()).contains(&speed)
    }

    pub fn problem(&self) -> Option<String> {
        if self.sections.is_empty() {
            return Some("its speed has no section".into());
        }
        if self.sections.windows(2).any(|w| w[0].at > w[1].at) {
            return Some("the sections of its speed are out of order".into());
        }
        None
    }

    pub fn percent(speed: f64) -> f64 {
        let percent = speed * 100.0;
        let places = if percent.abs() < 1.0 { 100.0 } else { 1.0 };
        (percent * places).round() / places
    }

    pub fn constant(speed: f64) -> Self {
        Self {
            sections: Arc::from([Section {
                at: 0,
                from: 0.0,
                speed,
                ease: None,
            }]),
            skip: 0,
            effect: None,
        }
    }

    pub fn scalar(&self) -> Option<f64> {
        match &*self.sections {
            [one] => Some(one.speed),
            _ => None,
        }
    }

    pub fn keyframes(&self) -> Vec<Keyframe> {
        self.sections
            .iter()
            .skip(1)
            .map(|s| Keyframe {
                frame: s.at,
                value: s.speed,
                ..Keyframe::default()
            })
            .collect()
    }

    pub fn label(&self) -> String {
        match self.scalar() {
            Some(0.0) => "freeze".to_string(),
            Some(x) => format!("{}%", (x * 100.0).round()),
            None => "ramp".to_string(),
        }
    }
}

impl<'a> ClipRef<'a> {
    pub fn to_clip(self) -> Clip {
        Clip {
            id: self.id.clone(),
            media: self.media.clone(),
            start: self.start,
            duration: self.duration,
            source_in: self.source_in,
            phase: self.phase,
            video: self.video,
            audio: self.audio.clone(),
            enabled: self.enabled,
            name: self.name.clone(),
            effects: self.effects.clone(),
            generator: self.generator.clone(),
            title: self.title.clone(),
            adjustment: self.adjustment,
            picture: self.picture.clone(),
            compound: self.compound.clone(),
            speed: self.speed.clone(),
            retime: self.retime,
            color: self.color.clone(),
            render_cache: self.render_cache,
            link: self.link,
            linked_at: self.linked_at,
            color_group: self.color_group.clone(),
            angle: self.angle,
            versions: self.versions.clone(),
            takes: self.takes.clone(),
            camera_raw: self.camera_raw.clone(),
            rendered: self.rendered,
            grade_modified: self.grade_modified,
            sound_channels: self.sound_channels.clone(),
            markers: self.markers.clone(),
        }
    }

    pub fn heard_audio(self) -> Option<&'a ClipAudio> {
        (self.audio.as_ref()).filter(|a| !a.muted && (self.enabled || self.compound.is_none()))
    }

    pub fn same_but_start<'b>(self, other: impl Into<ClipRef<'b>>) -> bool {
        let other = other.into();
        fn same_opt<T: PartialEq>(a: &T, b: &T) -> bool {
            std::ptr::eq(a, b) || a == b
        }
        self.duration == other.duration
            && self.source_in == other.source_in
            && self.phase == other.phase
            && self.video == other.video
            && self.enabled == other.enabled
            && self.adjustment == other.adjustment
            && self.retime == other.retime
            && self.render_cache == other.render_cache
            && self.link == other.link
            && self.linked_at == other.linked_at
            && self.angle == other.angle
            && self.rendered == other.rendered
            && self.grade_modified == other.grade_modified
            && same_opt(self.id, other.id)
            && same_opt(self.media, other.media)
            && same_opt(self.name, other.name)
            && same_opt(self.color, other.color)
            && same_opt(self.color_group, other.color_group)
            && same_opt(self.compound, other.compound)
            && same_opt(self.audio, other.audio)
            && same_opt(self.effects, other.effects)
            && same_opt(self.generator, other.generator)
            && same_opt(self.title, other.title)
            && same_opt(self.picture, other.picture)
            && same_opt(self.speed, other.speed)
            && same_opt(self.versions, other.versions)
            && same_opt(self.takes, other.takes)
            && same_opt(self.camera_raw, other.camera_raw)
            && same_opt(self.sound_channels, other.sound_channels)
            && same_opt(self.markers, other.markers)
    }

    pub(crate) fn has_mask(self) -> bool {
        let grade = self.picture.as_ref().and_then(|x| x.grade.as_ref());
        grade.is_some_and(|g| g.every_node().any(|d| d.magic_mask.is_some()))
    }

    pub fn grades(self) -> impl Iterator<Item = &'a Grade> {
        let live = self.picture.as_ref().and_then(|x| x.grade.as_ref());
        let kept = (self.versions.iter()).flat_map(|v| v.local.iter());
        live.into_iter()
            .chain(kept.filter_map(|v| v.grade.as_ref()))
    }

    pub(crate) fn shares_grade(self) -> bool {
        self.versions.as_ref().is_some_and(|v| v.remote)
    }

    pub fn shown_color(self, media: Option<&'a Media>) -> Option<&'a str> {
        self.color
            .as_deref()
            .or_else(|| media.and_then(|m| m.color.as_deref()))
    }

    pub fn is_generator(self) -> bool {
        self.generator.is_some() || self.title.is_some() || self.adjustment
    }

    pub(crate) fn take_sources(self) -> impl Iterator<Item = &'a TakeSource> {
        (self.takes.iter())
            .flat_map(|t| &t.list)
            .filter_map(|t| t.source.as_ref())
    }

    pub fn compound_refs(self) -> impl Iterator<Item = &'a str> {
        (self.compound.as_deref().into_iter())
            .chain(self.take_sources().filter_map(|s| s.compound.as_deref()))
    }

    pub fn takes_speed(self) -> bool {
        !self.is_generator() || self.is_offline()
    }

    pub(crate) fn compound_ends(self) -> Vec<(&'a str, i64)> {
        let own = self.compound.iter().map(|id| (id.as_str(), self.shown().1));
        let takes = self.take_sources().filter_map(|s| {
            let id = s.compound.as_deref()?;
            Some((id, s.source_in + s.duration))
        });
        own.chain(takes).collect()
    }

    pub fn followed(self) -> Vec<&'a str> {
        let Some(x) = &self.picture else {
            return Vec::new();
        };
        let masks = x.effects.iter().filter_map(|e| e.mask.as_ref());
        let own = x
            .follow
            .iter()
            .chain(masks.filter_map(|m| m.follow.as_ref()));
        let mut all: Vec<&str> = own.map(|f| f.clip.as_str()).collect();
        for g in x.grade.iter().chain(&x.pre_clip_grade) {
            g.each_follow(&mut |f| all.push(&f.clip));
        }
        all.sort_unstable();
        all.dedup();
        all
    }

    pub fn generates(self) -> bool {
        self.draws() || self.title.is_some()
    }

    pub fn is_block(self) -> bool {
        self.is_generator() || self.compound.is_some()
    }

    pub fn is_sound_block(self) -> bool {
        self.is_block() && !self.video
    }

    pub fn draws(self) -> bool {
        self.generator.as_ref().is_some_and(Generator::draws)
    }

    pub fn is_offline(self) -> bool {
        self.generator.as_ref().is_some_and(Generator::is_offline)
    }

    pub fn end(self) -> i64 {
        self.start + self.duration
    }

    pub fn pace(self) -> crate::pace::Pace {
        match &self.speed {
            None => crate::pace::Pace::default(),
            Some(s) => crate::pace::Pace::mapped(s.sections.clone(), s.skip),
        }
    }

    pub fn source_at(self, t: i64) -> i64 {
        match &self.speed {
            None => self.source_in + t - self.start,
            Some(_) => self.source_in + self.pace().offset(t - self.start),
        }
    }

    pub fn runs(self, a: i64, b: i64) -> Vec<(i64, i64)> {
        let pace = self.pace();
        let mut out = Vec::new();
        let mut x = a;
        while x < b {
            let y = pace.steady(x - self.start).map_or(b, |n| (x + n).min(b));
            out.push((x, y));
            x = y;
        }
        out
    }

    pub fn sound_at(self, t: f64) -> f64 {
        self.source_in as f64 + self.phase + self.pace().sound(t - self.start as f64)
    }

    pub fn shown(self) -> (i64, i64) {
        let (mut lo, mut hi) = (i64::MAX, i64::MIN);
        for (a, b) in self.runs(self.start, self.end()) {
            for s in [self.source_at(a), self.source_at(b - 1)] {
                (lo, hi) = (lo.min(s), hi.max(s));
            }
        }
        (lo, hi + 1)
    }

    pub fn unretimed(self) -> bool {
        !self.video
            && self.audio.as_ref().is_some_and(|a| a.elastic_wave.is_off())
            && self.speed.as_ref().is_some_and(|s| s.sections.len() > 1)
    }

    pub fn heard(self) -> Self {
        if !self.unretimed() {
            return self;
        }
        Self {
            speed: &NO_SPEED,
            ..self
        }
    }

    pub fn sound_span(self) -> Option<(f64, f64)> {
        self.audio.as_ref()?;
        let (a, b) = (self.start, self.end());
        if self.constant_speed().is_some() {
            if self.speed_at(self.start) == 0.0 {
                return None;
            }
            let (x, y) = (self.sound_at(a as f64), self.sound_at(b as f64));
            return Some((x.min(y), x.max(y)));
        }
        let pace = self.pace();
        let base = self.source_in as f64;
        let mut span: Option<(f64, f64)> = None;
        for (x, y) in self.runs(a, b) {
            let k = x - self.start;
            if pace.speed_at(k) == 0.0 {
                continue;
            }
            for t in [x, y] {
                let s = base + pace.sound_in(k, (t - self.start) as f64);
                span = Some(span.map_or((s, s), |(lo, hi)| (lo.min(s), hi.max(s))));
            }
        }
        span
    }

    pub fn room(self, tail: bool, have: Range<i64>) -> i64 {
        if self.unretimed() {
            return self.heard().room(tail, have);
        }
        let at = |n: i64| {
            let t = if tail {
                self.end() - 1 + n
            } else {
                self.start - n
            };
            have.contains(&self.source_at(t))
        };
        let span = (have.end - have.start) as f64;
        let pace = self.pace();
        let (reach, edge) = if tail {
            let last = pace.map.last().expect("a section");
            ((last.at - pace.skip - self.duration + 1).max(0), last.speed)
        } else {
            let reach = pace.map.get(1).map_or(0, |s| (pace.skip - s.at + 1).max(0));
            (reach, pace.map[0].speed)
        };
        if edge == 0.0 && (reach == 0 || at(reach)) {
            return i64::MAX / 4;
        }
        let slow = pace
            .map
            .iter()
            .map(|s| s.speed.abs())
            .filter(|&v| v > 0.0)
            .fold(f64::INFINITY, f64::min);
        let far = ((span + 2.0) / slow).min((i64::MAX / 4) as f64);
        let (mut lo, mut hi) = (0, (far as i64 + 2).saturating_add(reach));
        if !at(lo) {
            return 0;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if at(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }

    pub fn content_at(self, t: i64) -> i64 {
        match &self.speed {
            None => self.source_in + t - self.start,
            Some(s) => s.skip + t - self.start,
        }
    }

    pub fn in_step<'b>(self, other: impl Into<ClipRef<'b>>) -> bool {
        let other = other.into();
        if self.phase != other.phase || self.unretimed() != other.unretimed() {
            return false;
        }
        match (&self.speed, &other.speed) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                let step = match self.unretimed() {
                    true => b.skip - a.skip,
                    false => self.pace().offset(b.skip - a.skip),
                };
                a.sections == b.sections && other.source_in == self.source_in + step
            }
            _ => false,
        }
    }

    pub fn constant_speed(self) -> Option<f64> {
        match &self.speed {
            None => Some(1.0),
            Some(s) => s.scalar(),
        }
    }

    pub fn speed_at(self, t: i64) -> f64 {
        match &self.speed {
            None => 1.0,
            Some(s) => match s.scalar() {
                Some(x) => x,
                None => self.pace().speed_at(t - self.start),
            },
        }
    }

    pub fn is_frozen(self) -> bool {
        self.constant_speed() == Some(0.0)
    }
}

impl Clip {
    pub fn as_ref(&self) -> ClipRef<'_> {
        ClipRef {
            id: &self.id,
            media: &self.media,
            start: self.start,
            duration: self.duration,
            source_in: self.source_in,
            phase: self.phase,
            video: self.video,
            audio: &self.audio,
            enabled: self.enabled,
            name: &self.name,
            effects: &self.effects,
            generator: &self.generator,
            title: &self.title,
            adjustment: self.adjustment,
            picture: &self.picture,
            compound: &self.compound,
            speed: &self.speed,
            retime: self.retime,
            color: &self.color,
            render_cache: self.render_cache,
            link: self.link,
            linked_at: self.linked_at,
            color_group: &self.color_group,
            angle: self.angle,
            versions: &self.versions,
            takes: &self.takes,
            camera_raw: &self.camera_raw,
            rendered: self.rendered,
            grade_modified: self.grade_modified,
            sound_channels: &self.sound_channels,
            markers: &self.markers,
        }
    }

    pub fn heard_audio(&self) -> Option<&ClipAudio> {
        self.as_ref().heard_audio()
    }

    pub fn same_but_start<'a>(&self, other: impl Into<ClipRef<'a>>) -> bool {
        self.as_ref().same_but_start(other)
    }

    pub fn grades(&self) -> impl Iterator<Item = &Grade> {
        self.as_ref().grades()
    }

    pub fn grades_mut(&mut self) -> impl Iterator<Item = &mut Grade> {
        let live = self.picture.as_mut().and_then(|x| x.grade.as_mut());
        let kept = (self.versions.iter_mut()).flat_map(|v| v.local.iter_mut());
        live.into_iter()
            .chain(kept.filter_map(|v| v.grade.as_mut()))
    }

    pub(crate) fn shares_grade(&self) -> bool {
        self.as_ref().shares_grade()
    }

    pub const ADJUSTMENT_CLIP: &str = "Adjustment Clip";

    pub fn shown_color<'a>(&'a self, media: Option<&'a Media>) -> Option<&'a str> {
        self.as_ref().shown_color(media)
    }

    pub fn is_generator(&self) -> bool {
        self.as_ref().is_generator()
    }

    pub fn compound_refs(&self) -> impl Iterator<Item = &str> {
        self.as_ref().compound_refs()
    }

    pub fn compound_refs_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let takes = (self.takes.iter_mut())
            .flat_map(|t| &mut t.list)
            .filter_map(|t| t.source.as_mut())
            .filter_map(|s| s.compound.as_mut());
        self.compound.as_mut().into_iter().chain(takes)
    }

    pub fn takes_speed(&self) -> bool {
        self.as_ref().takes_speed()
    }

    pub fn followed(&self) -> Vec<&str> {
        self.as_ref().followed()
    }

    pub fn generates(&self) -> bool {
        self.as_ref().generates()
    }

    pub fn is_block(&self) -> bool {
        self.as_ref().is_block()
    }

    pub fn is_sound_block(&self) -> bool {
        self.as_ref().is_sound_block()
    }

    pub fn draws(&self) -> bool {
        self.as_ref().draws()
    }

    pub fn is_offline(&self) -> bool {
        self.as_ref().is_offline()
    }

    pub fn end(&self) -> i64 {
        self.as_ref().end()
    }

    pub fn pace(&self) -> crate::pace::Pace {
        self.as_ref().pace()
    }

    pub fn source_at(&self, t: i64) -> i64 {
        self.as_ref().source_at(t)
    }

    pub fn runs(&self, a: i64, b: i64) -> Vec<(i64, i64)> {
        self.as_ref().runs(a, b)
    }

    pub fn sound_at(&self, t: f64) -> f64 {
        self.as_ref().sound_at(t)
    }

    pub fn walk(&mut self, k: i64) {
        self.source_in += match self.unretimed() {
            true => k,
            false => self.pace().offset(k),
        };
        if let Some(s) = self.speed.as_mut() {
            s.skip += k;
        }
    }

    pub fn from_zero(mut self) -> Option<Self> {
        self.move_head((-self.start).max(0));
        (self.duration > 0).then_some(self)
    }

    pub fn move_head(&mut self, k: i64) {
        self.start += k;
        self.duration -= k;
        self.walk(k);
    }

    pub fn shown(&self) -> (i64, i64) {
        self.as_ref().shown()
    }

    pub fn unretimed(&self) -> bool {
        self.as_ref().unretimed()
    }

    pub fn heard(&self) -> ClipRef<'_> {
        self.as_ref().heard()
    }

    pub fn sound_span(&self) -> Option<(f64, f64)> {
        self.as_ref().sound_span()
    }

    pub fn room(&self, tail: bool, have: Range<i64>) -> i64 {
        self.as_ref().room(tail, have)
    }

    pub fn content_at(&self, t: i64) -> i64 {
        self.as_ref().content_at(t)
    }

    pub fn in_step<'a>(&self, other: impl Into<ClipRef<'a>>) -> bool {
        self.as_ref().in_step(other)
    }

    pub fn constant_speed(&self) -> Option<f64> {
        self.as_ref().constant_speed()
    }

    pub fn speed_at(&self, t: i64) -> f64 {
        self.as_ref().speed_at(t)
    }

    pub fn is_frozen(&self) -> bool {
        self.as_ref().is_frozen()
    }
}

pub const MAIN: &str = "V1";

pub fn block_clip(
    id: String,
    (start, duration): (i64, i64),
    title: Option<Title>,
    generator: Option<Generator>,
    adjustment: bool,
) -> Clip {
    Clip {
        id,
        start,
        duration,
        video: true,
        enabled: true,
        generator,
        title,
        adjustment,
        retime: crate::model::ClipRetime::Project,
        render_cache: crate::model::ClipCache::Auto,
        ..Clip::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClipAudio, Keyframe, Marker, Section, Speed};

    #[test]
    fn clip_ref_serializes_identically_to_clip() {
        let bare = Clip::default();
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            serde_json::to_string(&bare.as_ref()).unwrap()
        );
        let populated = Clip {
            id: "c1".into(),
            media: "m1".into(),
            start: 120,
            duration: 90,
            source_in: 15,
            phase: 0.25,
            video: true,
            audio: Some(ClipAudio {
                gain_db: -3.5,
                muted: true,
                gain_keys: vec![Keyframe {
                    frame: 10,
                    value: -1.0,
                    ..Keyframe::default()
                }],
                ..ClipAudio::default()
            }),
            enabled: false,
            name: Some("Named".into()),
            adjustment: true,
            speed: Some(Speed {
                skip: 0,
                effect: None,
                sections: std::sync::Arc::from([Section {
                    at: 0,
                    from: 0.0,
                    speed: 1.5,
                    ease: None,
                }]),
            }),
            color: Some("blue".into()),
            link: Some(7),
            linked_at: Some(50),
            color_group: Some("g1".into()),
            angle: Some(2),
            rendered: true,
            grade_modified: Some(99),
            sound_channels: vec![0, 1],
            markers: vec![Marker {
                id: "k1".into(),
                at: 5,
                duration: 1,
                name: "M".into(),
                color: "red".into(),
                note: String::new(),
                keywords: Vec::new(),
            }],
            ..Clip::default()
        };
        assert_eq!(
            serde_json::to_string(&populated).unwrap(),
            serde_json::to_string(&populated.as_ref()).unwrap()
        );
    }
}
