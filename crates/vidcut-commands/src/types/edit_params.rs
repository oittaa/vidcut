use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{
    Align, AudioTransition, Edge, MediaId, NormalizeMode, PictureTransition, TrackClip,
};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::{
    AudioPluginSet, CompressorSet, DialogueLevelerSet, EqualizerSet, NoiseReductionSet, ReverbSet,
    SoundFadeSet,
};
use vidcut_project::speech::Detect;
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::defaults::{
    insert_mode, min_speech, scene_threshold, silence_threshold, speech_threshold, yes,
};
use crate::types::{
    ClipAttribute, ClipPart, ClipRef, CueRef, KeyTiming, MoveMode, PasteKeyTiming, SourceParams,
    TimelineRef, TrackOrBusRef, TrackRef, TrimEdge,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditSmartInsert {
    #[serde(flatten)]
    pub source: SourceParams,
    pub playhead: TimeSpec,
    /// `false` ignores the timeline In/Out and keeps them.
    #[serde(default = "yes")]
    pub use_marks: bool,
}

impl EditSmartInsert {
    pub fn new(playhead: TimeSpec) -> Self {
        Self {
            source: SourceParams::default(),
            playhead,
            use_marks: yes(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditInsert {
    #[serde(flatten)]
    pub source: SourceParams,
    pub at: TimeSpec,
    /// Insert (F9): at the timeline In, or backtimed to a lone Out,
    /// instead of at `at`. In and Out cut the clip to their length. The
    /// marks clear after the edit.
    #[serde(default)]
    pub use_marks: bool,
    /// Past the end of V1, the clip goes in at `at`, and the gap before
    /// it stays, as on the Edit page. Without it, Ripple On puts the
    /// clip at the end of V1.
    #[serde(default)]
    pub gap: bool,
    /// Open the unlocked tracks, as Insert on the Edit page: a clip
    /// across the frame is cut, and the clips after it move right by
    /// the length of the new clip. A track with Sync Lock and Auto
    /// Select both off stays as it is, unless it takes a part of the
    /// new clip. The clip goes in at its frame, also past the end of V1.
    /// Not with `gap`.
    #[serde(default)]
    pub across: bool,
}

impl EditInsert {
    pub fn new(at: TimeSpec) -> Self {
        Self {
            source: SourceParams::default(),
            at,
            use_marks: false,
            gap: false,
            across: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditOverwrite {
    #[serde(flatten)]
    pub source: SourceParams,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// `false` ignores the timeline In/Out and writes at `at` (drag and
    /// drop places by position).
    #[serde(default = "yes")]
    pub use_marks: bool,
    /// On an audio track, put each clip on a layer above the clips
    /// that it covers, which stay whole (Layered Audio Editing).
    #[serde(default)]
    pub layered: bool,
}

impl Default for EditOverwrite {
    fn default() -> Self {
        Self {
            source: SourceParams::default(),
            at: None,
            use_marks: yes(),
            layered: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditRippleOverwrite {
    #[serde(flatten)]
    pub source: SourceParams,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// `false` ignores the timeline In/Out and replaces the clip at `at`.
    #[serde(default = "yes")]
    pub use_marks: bool,
    /// `true` keeps the timeline In and Out after the edit.
    #[serde(default)]
    pub keep_marks: bool,
}

impl Default for EditRippleOverwrite {
    fn default() -> Self {
        Self {
            source: SourceParams::default(),
            at: None,
            use_marks: yes(),
            keep_marks: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditPlaceOnTop {
    #[serde(flatten)]
    pub source: SourceParams,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// `false` ignores the timeline In/Out.
    #[serde(default = "yes")]
    pub use_marks: bool,
    /// With no marks, line up with the edit nearest `at` when it is
    /// within 5 frames (Place On Top on the Cut page).
    #[serde(default)]
    pub to_edit: bool,
}

impl Default for EditPlaceOnTop {
    fn default() -> Self {
        Self {
            source: SourceParams::default(),
            at: None,
            use_marks: yes(),
            to_edit: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditSourceOverwrite {
    #[serde(flatten)]
    pub source: SourceParams,
    /// The playhead. An edit with no marks reads it. With source marks, a
    /// playhead at or past the timeline's end lets the marks pass the end
    /// of every clip.
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// Line up by the file's synced group in place of the timecode. Only
    /// clips of that group count as the reference.
    #[serde(default)]
    pub group: bool,
    /// Keep the timeline marks, for the next file of an `apply`.
    #[serde(default)]
    pub keep_marks: bool,
    /// Line up as the Multi Source viewer does. It needs `range`. The
    /// reference is the clip at `at` that shows part of `range`, else the
    /// first clip that does. The playhead goes to the clip's end.
    #[serde(default)]
    pub grid: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditDissolve {
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    /// The selected clips (Ctrl+T): a dissolve on each of their edges
    /// instead, on their own tracks.
    #[serde(default)]
    pub clips: Vec<ClipRef>,
    #[serde(default)]
    pub length: Option<TimeSpec>,
    #[serde(default)]
    pub align: Align,
    /// Frames before the edit, with `after`, instead of `length` and
    /// `align`.
    #[serde(default)]
    pub before: Option<TimeSpec>,
    /// Frames after the edit, with `before`.
    #[serde(default)]
    pub after: Option<TimeSpec>,
    #[serde(default = "yes")]
    pub picture: bool,
    #[serde(default = "yes")]
    pub sound: bool,
    #[serde(default)]
    pub all: bool,
    /// A cross dissolve, a dip to color, an edge wipe, a smooth cut, a
    /// push or a slide.
    /// Left out, a cross dissolve.
    #[serde(default, skip_serializing_if = "PictureTransition::is_dissolve")]
    pub transition: PictureTransition,
    /// Cross Fade +3 dB, -3 dB or 0 dB, with optional independent `fade_in`
    /// and `fade_out` curves. Left out: Cross Fade +3 dB, or 0 dB with a
    /// smooth cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_transition: Option<AudioTransition>,
    /// Download the model of the Process of a smooth cut, if this
    /// computer doesn't have it yet, checked against its SHA-256.
    /// Without it, an export asks for it.
    #[serde(default)]
    pub download: bool,
}

impl Default for EditDissolve {
    fn default() -> Self {
        Self {
            at: None,
            track: None,
            clips: Vec::new(),
            length: None,
            align: Align::default(),
            before: None,
            after: None,
            picture: yes(),
            sound: yes(),
            all: false,
            transition: PictureTransition::default(),
            audio_transition: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditTransition {
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<PictureTransition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_transition: Option<AudioTransition>,
    /// Download the model of the Process of a smooth cut, if this
    /// computer doesn't have it yet, checked against its SHA-256.
    /// Without it, an export asks for it.
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditRemoveTransition {
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    #[serde(default = "yes")]
    pub picture: bool,
    #[serde(default = "yes")]
    pub sound: bool,
    #[serde(default)]
    pub all: bool,
}

impl Default for EditRemoveTransition {
    fn default() -> Self {
        Self {
            at: None,
            track: None,
            picture: yes(),
            sound: yes(),
            all: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditDeleteRange {
    pub range: RangeSpec,
    #[serde(default)]
    pub lift: bool,
    /// Ripple whatever Ripple On is, as Delete on the Edit page does.
    /// With `lift`, a gap is left.
    #[serde(default)]
    pub across: bool,
    /// Limit the edit to unlocked tracks with Auto Select on (or Sync Lock
    /// on too when rippling).
    #[serde(default)]
    pub auto_select: bool,
    /// The track of a selected gap on the Edit page. That track and each
    /// unlocked track with Sync Lock on ripple.
    #[serde(default)]
    pub track: Option<TrackRef>,
}

impl EditDeleteRange {
    pub fn new(range: RangeSpec) -> Self {
        Self {
            range,
            lift: false,
            across: false,
            auto_select: false,
            track: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditMove {
    pub clips: OneOrMany<ClipRef>,
    pub to: TimeSpec,
    #[serde(default = "insert_mode")]
    pub mode: MoveMode,
    #[serde(default)]
    pub track: Option<TrackRef>,
    /// Act on these clips alone, not on the clips linked to them
    /// (Linked Selection off). The clips stay in their link groups.
    #[serde(default)]
    pub alone: bool,
    /// Only with the `overwrite` mode. Keep the gaps whatever Ripple On is,
    /// as on the Edit page: V1 does not close where the clips were, and
    /// they go to `to` also past the end of V1. Only these clips and
    /// their linked clips move: cues and the clips of other tracks stay.
    #[serde(default)]
    pub gap: bool,
}

impl EditMove {
    pub fn new(clips: OneOrMany<ClipRef>, to: TimeSpec) -> Self {
        Self {
            clips,
            to,
            mode: insert_mode(),
            track: None,
            alone: false,
            gap: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditTrim {
    pub clip: ClipRef,
    pub edge: Edge,
    #[serde(default)]
    pub by: Option<TimeSpec>,
    #[serde(default)]
    pub to: Option<TimeSpec>,
    /// Override Ripple On for this trim.
    #[serde(default)]
    pub ripple: Option<bool>,
    /// Act on these clips alone, not on the clips linked to them
    /// (Linked Selection off). The clips stay in their link groups.
    #[serde(default)]
    pub alone: bool,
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
    pub across: bool,
    /// With `across`: more clip edges at the same frame that trim in
    /// the same ripple. The clips after each edge move as the clips
    /// after `clip` do.
    #[serde(default)]
    pub with: Vec<TrimEdge>,
    /// On an audio track, a clip that the trim covers goes whole to a
    /// layer above, and is not cut (Layered Audio Editing).
    #[serde(default)]
    pub layered: bool,
}

impl EditTrim {
    pub fn new(clip: ClipRef, edge: Edge) -> Self {
        Self {
            clip,
            edge,
            by: None,
            to: None,
            ripple: None,
            alone: false,
            across: false,
            with: Vec::new(),
            layered: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TakeAdd {
    pub clip: ClipRef,
    /// Media id (`m1`). Not with `compound` or `timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    /// A compound clip of the Media Pool, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<TimelineRef>,
    /// A timeline of the Media Pool, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineRef>,
    /// The part of the source, as TimeSpecs from its start. Left out:
    /// its marks, else all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<RangeSpec>,
}

impl TakeAdd {
    pub fn new(clip: ClipRef) -> Self {
        Self {
            clip,
            media: None,
            compound: None,
            timeline: None,
            range: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditCompound {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub name: Option<String>,
    /// The bin of its copy in the Media tab. Default: the top level.
    #[serde(default)]
    pub bin: Option<String>,
    /// Starting timecode of the compound clip. Default: `00:00:00:00`.
    #[serde(default)]
    pub start_tc: Option<TimeSpec>,
    /// Take these clips alone, not the clips linked to them (Linked
    /// Selection off).
    #[serde(default)]
    pub alone: bool,
}

impl EditCompound {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            name: None,
            bin: None,
            start_tc: None,
            alone: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditRippleDeleteSilence {
    pub clips: OneOrMany<ClipRef>,
    /// Cut exactly these parts and find none: each `start..end`
    /// (timeline frames, `end` excluded) inside its `clip`, one of
    /// `clips`, and parts of a clip apart. `detect` and its settings are
    /// then unused.
    #[serde(default)]
    pub parts: Option<Vec<ClipPart>>,
    /// What counts as silence.
    #[serde(default)]
    pub detect: Detect,
    /// Sound below this level (dBFS) is silence (`detect: level`), from
    /// -100 to 10.
    #[serde(default = "silence_threshold")]
    pub threshold_db: f64,
    /// Speech probability (0..1) from which a moment is speech
    /// (`detect: speech`).
    #[serde(default = "speech_threshold")]
    pub speech_threshold: f64,
    /// Shorter speech doesn't count (`detect: speech`).
    #[serde(default = "min_speech")]
    pub min_speech: TimeSpec,
    /// Silence kept before each audible part ("pre head"). With
    /// `detect: level`, from 0 to 60 frames, and none by default. With
    /// `detect: speech`, 0.15 s by default.
    #[serde(default)]
    pub pre_head: Option<TimeSpec>,
    /// Silence kept after each audible part ("post tail"). With
    /// `detect: level`, from 0 to 60 frames, and none by default. With
    /// `detect: speech`, 0.15 s by default.
    #[serde(default)]
    pub post_tail: Option<TimeSpec>,
    /// The shortest silence removed ("minimum to trip"). With
    /// `detect: level`, from 2 to 60 frames, and 30 by default. With
    /// `detect: speech`, 0.5 s by default.
    #[serde(default)]
    pub min: Option<TimeSpec>,
    /// Cross Fade Audio: a 2-frame Cross Fade 0 dB on the sound where
    /// two parts that stay meet after the cut.
    #[serde(default)]
    pub cross_fade: bool,
    /// `detect: speech` hears with transcribe.cpp's library and Silero VAD:
    /// download them if this computer doesn't have them yet, each checked
    /// against its SHA-256. Without it, a missing one is an error that
    /// says what would be downloaded.
    #[serde(default)]
    pub download: bool,
}

impl EditRippleDeleteSilence {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            parts: None,
            detect: Detect::default(),
            threshold_db: silence_threshold(),
            speech_threshold: speech_threshold(),
            min_speech: min_speech(),
            pre_head: None,
            post_tail: None,
            min: None,
            cross_fade: false,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditDetectSceneCuts {
    pub clips: OneOrMany<ClipRef>,
    /// Scene score (0..100) from which a frame starts a new shot.
    #[serde(default = "scene_threshold")]
    pub threshold: f64,
}

impl EditDetectSceneCuts {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            threshold: scene_threshold(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditTrimToPlayhead {
    pub edge: Edge,
    pub at: TimeSpec,
    #[serde(default)]
    pub clips: Vec<ClipRef>,
    #[serde(default)]
    pub ripple: Option<bool>,
    /// As Trim Start and Trim End on the Edit page. Without `clips`, the
    /// clips under `at` on each unlocked track with Auto Select on. With
    /// `ripple`, each unlocked track with Sync Lock on moves too. When
    /// the edges are at different frames, the clip of the lowest video
    /// track ripples, and the others are trimmed first with no ripple.
    /// A track with no trimmed clip moves at an edit within 1 second of
    /// the old edge, as with `edit.trim`.
    #[serde(default)]
    pub across: bool,
}

impl EditTrimToPlayhead {
    pub fn new(edge: Edge, at: TimeSpec) -> Self {
        Self {
            edge,
            at,
            clips: Vec::new(),
            ripple: None,
            across: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditChangeDuration {
    pub clips: OneOrMany<ClipRef>,
    pub duration: TimeSpec,
    #[serde(default)]
    pub ripple: Option<bool>,
    /// Extend Beyond Clip Length: the rest of a duration longer than the
    /// media becomes a gap after the clip, where the edit ripples.
    #[serde(default)]
    pub extend: bool,
    /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
    /// does on the Edit page.
    #[serde(default)]
    pub across: bool,
}

impl EditChangeDuration {
    pub fn new(clips: OneOrMany<ClipRef>, duration: TimeSpec) -> Self {
        Self {
            clips,
            duration,
            ripple: None,
            extend: false,
            across: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditChangeSpeed {
    pub clips: OneOrMany<ClipRef>,
    pub speed: f64,
    #[serde(default)]
    pub ripple: Option<bool>,
    /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
    /// does on the Edit page.
    #[serde(default)]
    pub across: bool,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// Where the Transform, Crop and Composite keyframes go. Default:
    /// `maintain`.
    #[serde(default)]
    pub keyframes: KeyTiming,
    /// Download the model of the Retime Process that the clips then use,
    /// if this computer doesn't have it yet, checked against its SHA-256.
    /// Without it, an export asks for it.
    #[serde(default)]
    pub download: bool,
}

impl EditChangeSpeed {
    pub fn new(clips: OneOrMany<ClipRef>, speed: f64) -> Self {
        Self {
            clips,
            speed,
            ripple: None,
            across: false,
            at: None,
            keyframes: KeyTiming::default(),
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditRateStretch {
    pub clip: ClipRef,
    pub edge: Edge,
    pub to: TimeSpec,
    #[serde(default)]
    pub ripple: Option<bool>,
    #[serde(default)]
    pub across: bool,
    #[serde(default)]
    pub keyframes: KeyTiming,
    #[serde(default)]
    pub alone: bool,
}

impl EditRateStretch {
    pub fn new(clip: ClipRef, edge: Edge, to: TimeSpec) -> Self {
        Self {
            clip,
            edge,
            to,
            ripple: None,
            across: false,
            keyframes: KeyTiming::default(),
            alone: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SpeedSet {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    pub speed: f64,
    #[serde(default)]
    pub ripple: Option<bool>,
    /// The clip's length follows the change, as with ripple, and the
    /// later clips stay: a longer clip writes over the next clip, and a
    /// shorter one leaves a gap (the Selection tool on the Edit page).
    /// Not with `ripple` true.
    #[serde(default)]
    pub overwrite: bool,
    /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
    /// does on the Edit page. Not with `overwrite`.
    #[serde(default)]
    pub across: bool,
    /// Download the model of the Retime Process that the clips then use,
    /// if this computer doesn't have it yet, checked against its SHA-256.
    /// Without it, an export asks for it.
    #[serde(default)]
    pub download: bool,
}

impl SpeedSet {
    pub fn new(clips: OneOrMany<ClipRef>, speed: f64) -> Self {
        Self {
            clips,
            at: None,
            speed,
            ripple: None,
            overwrite: false,
            across: false,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SpeedReverse {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default = "yes")]
    pub backward: bool,
}

impl SpeedReverse {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            at: None,
            backward: yes(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditCopy {
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    #[serde(default)]
    pub range: Option<RangeSpec>,
    #[serde(default)]
    pub cues: Option<OneOrMany<CueRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineRef>,
    /// With `range`: take only unlocked tracks whose Auto Select is on.
    #[serde(default)]
    pub auto_select: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditCut {
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    #[serde(default)]
    pub range: Option<RangeSpec>,
    #[serde(default)]
    pub ranges: Option<Vec<RangeSpec>>,
    #[serde(default)]
    pub cues: Option<OneOrMany<CueRef>>,
    /// With `clips`: leave a gap, with no ripple (Ctrl+X on the Edit
    /// page).
    #[serde(default)]
    pub lift: bool,
    /// With `clips` or `range`: ripple the tracks as `edit.delete` with
    /// `across` does (Ripple Cut on the Edit page).
    #[serde(default)]
    pub across: bool,
    /// With `range`: copy only unlocked tracks whose Auto Select is on.
    #[serde(default)]
    pub auto_select: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EditPaste {
    #[serde(default)]
    pub clips: Option<Vec<TrackClip>>,
    /// Compound definitions used by `clips`, as `edit.copy` and `edit.cut`
    /// give them. Missing definitions are restored as removed from the Media tab.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<vidcut_project::model::NamedCompound>,
    #[serde(default)]
    pub cues: Option<Vec<vidcut_project::model::TrackCue>>,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub insert: bool,
    /// With `insert` and no clip from V1: every unlocked track opens at
    /// `at` to make room, instead of an overwrite (Paste in the
    /// Transcription window).
    #[serde(default)]
    pub all_tracks: bool,
    /// On an audio track, put each clip on a layer above the clips
    /// that it covers, which stay whole (Layered Audio Editing).
    #[serde(default)]
    pub layered: bool,
    /// With `insert`: open each unlocked track that takes a pasted clip,
    /// or has Auto Select or Sync Lock on, at `at`, by the length of the
    /// clips (Paste Insert on the Edit page). Without `insert` or with
    /// `across`: with Auto Select off on a track, the clips of its kind go
    /// to the lowest track of that kind with Auto Select on, or to a new
    /// track.
    #[serde(default)]
    pub across: bool,
    /// Paste only this much of the clips, from their start (Paste over
    /// selected words in the Transcription window).
    #[serde(default)]
    pub duration: Option<TimeSpec>,
    /// Clear the timeline In and Out in the same step, as Paste in the
    /// Transcription window on the Edit page does.
    #[serde(default)]
    pub clear_marks: bool,
    /// The frame rate of the timeline they were copied from, as
    /// `edit.copy` gives it. At another rate than this timeline's, their
    /// frames are counted again by time. Default: this timeline's rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
    /// The playhead at the copy, as `edit.copy` gives it: a frame of the
    /// timeline that the clips were copied from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_at: Option<i64>,
    /// Keep the distance of the clips from `copied_at` (Paste on the Audio
    /// page): a clip that started 10 frames before it starts 10 frames
    /// before `at`. No clip starts before frame 0: the clips then move
    /// later as one group. Without it, without `copied_at`, or with
    /// `duration` (a paste into a range), the first clip starts at `at`.
    #[serde(default)]
    pub keep_distance: bool,
    /// Keep each clip on the track named in `clips` instead of moving it to
    /// an Auto Select track.
    #[serde(default)]
    pub exact_tracks: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct InsertAdd {
    /// The audio track (`A1`) or bus (`B1`).
    pub track: TrackOrBusRef,
    /// The effect.
    pub effect: vidcut_project::model::InsertEffect,
    /// The catalog id or name of an audio plugin when `effect` is
    /// `plugin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// The format of the audio plugin (`vst3`, `au` or `clap`) to
    /// disambiguate or add an uninstalled plugin by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<vidcut_project::model::PluginFormat>,
    /// Optional display name when adding an uninstalled plugin by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The number of the new insert, from 1. The inserts from there on
    /// move down by one. Left out, after the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}

impl InsertAdd {
    pub fn new(track: TrackOrBusRef, effect: vidcut_project::model::InsertEffect) -> Self {
        Self {
            track,
            effect,
            plugin: None,
            format: None,
            name: None,
            at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct InsertSet {
    /// The audio track (`A1`) or bus (`B1`).
    pub track: TrackOrBusRef,
    /// The number of the insert, from 1.
    pub insert: usize,
    /// The switch. Off keeps the settings, and the sound passes as it
    /// is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Replace the effect with this one, with its usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<vidcut_project::model::InsertEffect>,
    /// The settings of a Noise Reduction insert: each field given
    /// replaces its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_reduction: Option<NoiseReductionSet>,
    /// The settings of a Reverb insert: each field given replaces its
    /// own. A track of more than 2 channels takes no Reverb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<ReverbSet>,
    /// The settings of an audio plugin insert: each field given
    /// replaces its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<Box<AudioPluginSet>>,
}

impl InsertSet {
    pub fn new(track: TrackOrBusRef, insert: usize) -> Self {
        Self {
            track,
            insert,
            on: None,
            effect: None,
            noise_reduction: None,
            reverb: None,
            plugin: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct InsertMove {
    /// The audio track (`A1`) or bus (`B1`).
    pub track: TrackOrBusRef,
    /// The number of the insert, from 1.
    pub insert: usize,
    /// The track (`A2`) or bus (`B2`) that it goes to. Must match the
    /// kind of `track`. Left out, its own strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_track: Option<TrackOrBusRef>,
    /// The number that it takes there, from 1. Left out, after the
    /// last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    /// Keep the insert where it is, and put a copy at the new place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copy: bool,
}

impl InsertMove {
    pub fn new(track: TrackOrBusRef, insert: usize) -> Self {
        Self {
            track,
            insert,
            to_track: None,
            to: None,
            copy: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ClipSet {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub muted: Option<bool>,
    /// The volume. A clip with volume keyframes gets it as a keyframe
    /// at `at`, also outside the clip (decision D82).
    #[serde(default)]
    pub gain_db: Option<f64>,
    /// Added to the volume, in dB (Increase and Decrease Audio Level).
    /// The volume stops at -100 and +30 dB. On a clip with volume
    /// keyframes, each keyframe goes up or down by it. A clip with no
    /// sound is left as it is. Not with `gain_db`.
    #[serde(default)]
    pub gain_by: Option<f64>,
    /// The pan, from -100 (all the way left) to 100 (all the way right).
    /// 0 is the middle. A value past an end is set to that end. A clip
    /// with pan keyframes gets it as a keyframe at `at`, also outside
    /// the clip.
    #[serde(default)]
    pub pan: Option<f64>,
    /// The switch of the pan. Off keeps the pan, and the sound plays as
    /// at 0. On brings the pan back.
    #[serde(default)]
    pub pan_on: Option<bool>,
    /// The equalizer: each field given replaces its own. A clip starts
    /// with none, and its sound plays as with the equalizer off. `{}`
    /// puts on a flat one. null makes it off again, with the usual bands.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub equalizer: Option<Option<EqualizerSet>>,
    /// The Dialogue Leveler: each field given replaces its own, and null
    /// takes it off with its settings. `{"on": true}` turns it on, and
    /// `{"on": false}` turns it off and keeps its settings.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub dialogue_leveler: Option<Option<DialogueLevelerSet>>,
    /// The compressor: each field given replaces its own, and null takes
    /// it off with its settings. `{}` puts on one with the usual values.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub compressor: Option<Option<CompressorSet>>,
    /// Noise Reduction: each field given replaces its own, and null takes
    /// it off with its settings. `{}` puts on one with the usual values.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub noise_reduction: Option<Option<NoiseReductionSet>>,
    /// The Reverb: each field given replaces its own, and null takes it
    /// off with its settings. `{}` puts on one with the usual values. A
    /// clip on a track of more than 2 channels takes no Reverb.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub reverb: Option<Option<ReverbSet>>,
    /// The fade in at the start of the sound: each field given replaces
    /// its own, and null takes it off. The fade in and the fade out
    /// together are not longer than the clip.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub fade_in: Option<Option<SoundFadeSet>>,
    /// The fade out at the end of the sound, as `fade_in`.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub fade_out: Option<Option<SoundFadeSet>>,
    /// Where `gain_db` or `pan` goes as a keyframe on clips with volume or
    /// pan keyframes: the playhead by default.
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// Empty string clears the name.
    #[serde(default)]
    pub name: Option<String>,
    /// Clip Color: orange, apricot, yellow, lime, olive, green, teal,
    /// navy, blue, purple, violet, pink, tan, beige, brown or
    /// chocolate. Empty string clears it, and the clip shows its
    /// media's color.
    #[serde(default)]
    pub color: Option<String>,
    /// Voice Isolation's Amount, from 0 to 100: that much of the voice
    /// the model hears in the sound, mixed with the rest of it. At 0 the
    /// sound equals the source, and the model does not run. Given alone,
    /// it also turns the switch on. A clip never given a switch or an
    /// Amount follows its track's. The model runs on this computer and
    /// is downloaded once, when `download` allows it.
    #[serde(default)]
    pub voice_isolation: Option<f64>,
    /// Voice Isolation's switch. Off keeps the Amount, and the clip stays
    /// off when its track has it on. On brings the Amount back. The first
    /// time on, the Amount is 100.
    #[serde(default)]
    pub voice_isolation_on: Option<bool>,
    /// Retime Process: how the clips make a frame that falls between two
    /// of their source frames, at a speed change or where their media's
    /// frame rate isn't the timeline's. `project` follows the Retime
    /// Process of the project settings.
    #[serde(default)]
    pub retime: Option<vidcut_project::model::ClipRetime>,
    /// Render Cache: `auto` follows the mode of the project, and `on`
    /// renders the clips in both modes. `off` keeps their slow media and
    /// AI Upscale out of both.
    #[serde(default)]
    pub render_cache: Option<vidcut_project::model::ClipCache>,
    /// Elastic Wave: how the sound plays the speed keyframes. `off`
    /// plays the sound at 100%. `voice` is for speech and singing, and
    /// `general_purpose` for music and effects: both keep the pitch.
    /// `varispeed` changes the pitch with the speed. A picture clip
    /// passes it to its linked sound clips.
    #[serde(default)]
    pub elastic_wave: Option<vidcut_project::model::ElasticWave>,
    /// Audio Channel: the channel of the file, counted from 1 over all
    /// its audio streams, that a sound clip of one channel plays. It also
    /// sets each sound clip of one channel of the same file that is
    /// linked with it.
    #[serde(default)]
    pub channel: Option<u32>,
    /// Download Voice Isolation's model, or the model of the Retime
    /// Process that the clips then use, if this computer doesn't have it
    /// yet, checked against its SHA-256. Without it, a missing Voice
    /// Isolation model is an error that says what would be downloaded;
    /// an export asks for the other.
    #[serde(default)]
    pub download: bool,
}

impl ClipSet {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            enabled: None,
            muted: None,
            gain_db: None,
            gain_by: None,
            pan: None,
            pan_on: None,
            equalizer: None,
            dialogue_leveler: None,
            compressor: None,
            noise_reduction: None,
            reverb: None,
            fade_in: None,
            fade_out: None,
            at: None,
            name: None,
            color: None,
            voice_isolation: None,
            voice_isolation_on: None,
            retime: None,
            render_cache: None,
            elastic_wave: None,
            channel: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ClipPasteAttributes {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ClipRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied: Option<Vec<TrackClip>>,
    /// The frame rate that `copied` counts its frames at, as `edit.copy`
    /// returns it. Default: the rate of the timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<Vec<String>>,
    pub attributes: Vec<ClipAttribute>,
    /// Where the keyframes go in each clip. Default: `maintain`.
    #[serde(default)]
    pub keyframes: PasteKeyTiming,
    /// With `speed`: the length of each clip changes with its speed,
    /// and the clips after it move (Ripple Sequence). Without, each clip
    /// keeps its length.
    #[serde(default)]
    pub ripple: bool,
}

impl ClipPasteAttributes {
    pub fn new(clips: OneOrMany<ClipRef>, attributes: Vec<ClipAttribute>) -> Self {
        Self {
            clips,
            from: None,
            copied: None,
            fps: None,
            flags: None,
            attributes,
            keyframes: PasteKeyTiming::default(),
            ripple: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ClipNormalize {
    pub clips: OneOrMany<ClipRef>,
    /// What is measured and brought to `target`. Default: `youtube`.
    #[serde(default)]
    pub mode: NormalizeMode,
    /// The level to reach: LUFS with a loudness mode (-30 to 0), dBFS
    /// with `sample_peak` and dBTP with `true_peak` (-20 to 0). Default:
    /// the mode's. A mode with a fixed target takes only that value.
    #[serde(default)]
    pub target: Option<f64>,
    /// The highest true peak allowed, in dBTP (-20 to 0), for a mode
    /// that has a peak limit. The volume stops where the peaks reach it,
    /// even below `target`. Default: the mode's. A fixed limit takes only
    /// that value.
    #[serde(default)]
    pub peak_limit: Option<f64>,
    /// Set Level Relative: the clips count as one, so the loudest, with
    /// its volume, reaches `target`, and every volume changes by the
    /// same dB. Otherwise (Independent) each clip reaches `target`, and
    /// a silent clip keeps its volume.
    #[serde(default)]
    pub relative: bool,
}

impl ClipNormalize {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            mode: NormalizeMode::default(),
            target: None,
            peak_limit: None,
            relative: false,
        }
    }
}
