use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shared::SharedVec;
use crate::time::Rational;

use super::audio::{first_bus, is_first_bus};
use super::tracks::NamedTracks;
use super::*;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    /// Picture clips (`V1`, `V2`, …).
    Video,
    /// Sound clips (`A1`, `A2`, …).
    Audio,
}

impl TrackKind {
    pub fn letter(self) -> char {
        match self {
            Self::Video => 'V',
            Self::Audio => 'A',
        }
    }
}

fn is_bare(transitions: &Transitions) -> bool {
    transitions.is_empty()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "C: Deserialize<'de>, R: Deserialize<'de>, S: Deserialize<'de>"))]
#[schemars(rename = "Track")]
pub struct Track<C = SharedVec<Timed>, R = TrackId, S = BusOrTrack> {
    /// `V<N>` or `A<N>`, by position: video tracks count up from V1, audio
    /// tracks from A1.
    pub id: R,
    pub kind: TrackKind,
    /// Sorted by `start`, never overlapping. On an audio track with
    /// `layers`, the bottom layer.
    pub clips: C,
    /// The layers of an audio track above `clips`, the lowest first. Each
    /// is sorted by `start`, never overlapping. Where a clip covers a clip
    /// of a lower layer, only the upper one is heard, except during the
    /// fades of the upper clip. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<C>,
    pub locked: bool,
    /// The sound of this audio track is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// While any audio track is soloed, only the soloed tracks and the Solo
    /// Safe tracks are heard (the mixer). Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// Solo Safe: the track is heard also while other tracks are soloed.
    /// Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_safe: bool,
    /// The mixer fader of an audio track, in dB, from -100 to 10. -100
    /// stands for the fader's bottom, minus infinity: the track is silent.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// Voice Isolation on the clips of an audio track that have none of
    /// their own. Left out, it is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolation>,
    /// The Dialogue Leveler of an audio track, on the mix of its clips,
    /// before its Dynamics. It runs on a track of one or two channels.
    /// Left out when the track has none, as a new track: then it is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue_leveler: Option<DialogueLeveler>,
    /// Ducking: an audio track dips where its sources are active (decision
    /// D76). Left out when the track has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<Duck<R>>,
    /// The effects on the inserts of the Mixer strip of an audio track, in
    /// the order that they run: at most 6. They run on the mix of its
    /// clips, after its Dialogue Leveler and before its Dynamics. Left out
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<Insert>,
    /// Effects In: the inserts of an audio track are heard. Off, each one
    /// keeps its settings, and the sound passes as it is. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub effects_in: bool,
    /// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on an audio
    /// track. Left out at the default `fx_dy_eq`.
    #[serde(default, skip_serializing_if = "EffectsOrder::is_default")]
    pub effects_order: EffectsOrder,
    /// Path Settings Trim gain of an audio track, in dB, from -18 to 24.
    /// Applied after Track FX and before inserts, Dynamics and equalizer.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub trim_db: f64,
    /// Path Settings Trim polarity invert of an audio track. Applied with
    /// `trim_db` after Track FX and before inserts, Dynamics and equalizer.
    /// Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// The equalizer of an audio track, after its Dynamics and before its
    /// fader. Left out when the track has none, as a new track: then it is
    /// off, with the usual bands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<TrackEqualizer>,
    /// The Dynamics of an audio track, after its ducking and before its
    /// equalizer. Left out when the track has none, as a new track: then
    /// they are on, with each module off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<TrackDynamics<S>>,
    /// The pan of an audio track, after its equalizer and before its
    /// fader, from -100 (all the way left) to 100 (all the way right). The
    /// pan of each clip adds to it. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The switch of the pan of an audio track. Off keeps the pan, and the
    /// sound plays as at 0. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pan_on: bool,
    /// Video of this track is shown (video tracks only).
    pub video_enabled: bool,
    /// The channels of an audio track. It plays the first channels of each
    /// clip, as many as it has. A clip of one channel plays on each side of
    /// a Mono or Stereo track, and on channel 1 of the other tracks. Left
    /// out when stereo, and on a video track.
    #[serde(default, skip_serializing_if = "TrackFormat::is_stereo")]
    pub format: TrackFormat,
    /// The buses of its timeline that an audio track outputs to (`B2`), at
    /// most 10. A track with none is heard only through its sends. Inside a
    /// compound clip, the track goes to the track that holds the clip
    /// instead. Left out when it is `B1` alone, as on a new track.
    #[serde(default = "first_bus", skip_serializing_if = "is_first_bus")]
    pub outputs: Vec<BusId>,
    /// The Bus Sends of an audio track, in the order made: at most 10, one
    /// to each bus at most, and none to a bus of its `outputs`. A track with
    /// no outputs is heard through its sends. Inside a compound clip, they
    /// have no effect. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<BusSend>,
    /// The VCA of its timeline that an audio track is on (`VCA1`). Not on a
    /// track of a compound clip. Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<VcaId>,
    /// The automation of an audio track: its fader, its pan and its mute
    /// over time. Not on a track of a compound clip. Left out when it has
    /// no points.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::Automation::is_empty"
    )]
    pub automation: crate::automation::Automation,
    /// The automation arm button of an audio track. With Touch off, a
    /// control of an armed track writes in a pass of automation recording,
    /// as in Latch. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation_armed: bool,
    /// A name shown in the track header and the mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Sync Lock: the track moves with the ripple of an edit on another
    /// track. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub sync_lock: bool,
    /// Auto Select: the edits of the timeline take the track in. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub auto_select: bool,
    /// The color of the track header. Left out for the default color: blue
    /// for a video track, green for an audio track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Position Lock of this track: no edit moves its clips left, right or
    /// to another track, and nothing ripples it. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_lock: bool,
    /// Transitions on its edit points, carried from another editor: picture
    /// transitions on a video track, sound transitions on an audio track.
    #[serde(default, skip_serializing_if = "is_bare")]
    pub transitions: Transitions,
    /// Off, the render cache's User mode renders none of its speed
    /// changes, Retime Processes, transitions, opacity and composite modes
    /// (video tracks only). Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub render_cache: bool,
    /// Monitor: this audio track appears in the Monitor source list. Left out
    /// when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub monitor: bool,
    /// Automatic Delay Compensation: aligns the latency of this audio track's
    /// inserts in playback and export. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub adc: bool,
}

/// Typed summary of a kept OTIO `Stack`, read once at import so the
/// project does not open `kept_otio` outside the interop crate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeptCompound {
    /// Whether the kept stack contains any clips or nested stacks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_clips: bool,
    /// Whether the kept stack represents an OTIO `Timeline Clip`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_timeline: bool,
    /// Sequence IDs of this stack and any nested stacks inside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence_ids: Vec<String>,
}

/// A compound clip definition: its tracks, markers and format live here once,
/// and clips on timelines refer to it by `id` (`Clip::compound`). Its frame
/// rate is the rate of the timeline where it was made. Its tracks are empty
/// while offline, and its start timecode is left out at 0.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "T: Default + Deserialize<'de>"))]
#[schemars(rename = "Compound")]
pub struct Compound<T: Default = Tracks> {
    /// `t<N>`, never reused.
    pub id: TimelineId,
    pub name: String,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// Removed from the Media tab while clips still refer to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// OTIO `Sequence ID` for interchange with other editors.
    pub sequence_id: String,
    /// Its length in frames at `fps`.
    pub frames: i64,
    #[serde(flatten)]
    pub sheet: Sheet<T>,
    /// Preserved OTIO `Stack` from an imported file (foreign metadata, or
    /// full contents while media are offline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_otio: Option<Kept>,
    /// Typed summary of `kept_otio`, read once at import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<KeptCompound>,
    /// A multicam clip: angle n is its video track `Vn` and its audio track
    /// `An`, and each of its clips on a timeline shows one angle
    /// (`Clip::angle`). Left out on a compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multicam: bool,
    /// Audio track mapping mode for a multicam clip. Left out at `source`.
    #[serde(default, skip_serializing_if = "MulticamAudio::is_source")]
    pub multicam_audio: MulticamAudio,
}

#[derive(Serialize)]
pub(super) struct CompoundOut<'a, T> {
    id: TimelineId,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
    sequence_id: &'a str,
    fps: Rational,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    drop_frame: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    start_tc: i64,
    frames: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    tracks: Option<T>,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_otio: Option<&'a Kept>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kept: Option<&'a KeptCompound>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(skip_serializing_if = "MulticamAudio::is_source")]
    multicam_audio: MulticamAudio,
}

pub type NamedCompound = Compound<Vec<NamedTrack>>;

impl<'a, T> CompoundOut<'a, T> {
    fn from_sheet<U: Default>(k: &'a Compound<U>, tracks: Option<T>) -> Self {
        Self {
            id: k.id,
            name: &k.name,
            bin: &k.bin,
            removed: k.removed,
            sequence_id: &k.sequence_id,
            fps: k.sheet.fps,
            drop_frame: k.sheet.drop_frame,
            start_tc: k.sheet.start_tc,
            frames: k.frames,
            tracks,
            marks: &k.sheet.marks,
            markers: &k.sheet.markers,
            kept_otio: k.kept_otio.as_ref(),
            kept: k.kept.as_ref(),
            multicam: k.multicam,
            multicam_audio: k.multicam_audio,
        }
    }

    pub(super) fn of(
        k: &'a Compound,
        s: Contents<'a>,
        tracks: impl FnOnce(&'a Tracks) -> T,
    ) -> Self {
        Self::from_sheet(k, (!s.tracks.is_empty()).then(|| tracks(s.tracks)))
    }
}

impl Serialize for Compound {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        CompoundOut::of(self, self.contents(), |t| t).serialize(s)
    }
}

impl Serialize for NamedCompound {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let tracks = (!self.sheet.tracks.is_empty()).then_some(self.sheet.tracks.as_slice());
        CompoundOut::from_sheet(self, tracks).serialize(s)
    }
}

impl NamedCompound {
    pub fn read(self, alloc: impl FnMut() -> TrackId) -> vidcut_base::error::Result<Compound> {
        let tracks = Tracks::read(self.sheet.tracks, alloc)?;
        Ok(Compound {
            id: self.id,
            name: self.name,
            bin: self.bin,
            removed: self.removed,
            sequence_id: self.sequence_id,
            frames: self.frames,
            sheet: Sheet {
                fps: self.sheet.fps,
                drop_frame: self.sheet.drop_frame,
                start_tc: self.sheet.start_tc,
                tracks,
                marks: self.sheet.marks,
                markers: self.sheet.markers,
            },
            kept_otio: self.kept_otio,
            kept: self.kept,
            multicam: self.multicam,
            multicam_audio: self.multicam_audio,
        })
    }
}

impl Compound {
    pub fn to_named(&self) -> NamedCompound {
        let tracks = (0..self.sheet.tracks.len())
            .map(|i| self.sheet.tracks.write_track(i))
            .collect();
        NamedCompound {
            id: self.id,
            name: self.name.clone(),
            bin: self.bin.clone(),
            removed: self.removed,
            sequence_id: self.sequence_id.clone(),
            frames: self.frames,
            sheet: Sheet {
                fps: self.sheet.fps,
                drop_frame: self.sheet.drop_frame,
                start_tc: self.sheet.start_tc,
                tracks,
                marks: self.sheet.marks.clone(),
                markers: self.sheet.markers.clone(),
            },
            kept_otio: self.kept_otio.clone(),
            kept: self.kept.clone(),
            multicam: self.multicam,
            multicam_audio: self.multicam_audio,
        }
    }

    pub fn named(&self) -> impl Serialize + '_ {
        CompoundOut::of(self, self.contents(), NamedTracks)
    }

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        self.sheet.timecode_at(fps)
    }

    pub fn contents(&self) -> Contents<'_> {
        Contents {
            tracks: &self.sheet.tracks,
            marks: &self.sheet.marks,
            markers: &self.sheet.markers,
            subtitles: &[],
        }
    }

    pub fn has_picture(&self) -> bool {
        self.sheet.has_picture()
    }

    pub fn has_sound(&self) -> bool {
        self.sheet.has_sound()
    }
}

/// Where an open compound clip writes its edits back when closed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompoundTarget {
    Clip { clip: ClipId },
    Pooled { compound: TimelineId },
}

/// One open compound clip, outermost first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenCompound {
    /// The compound definition in [`Project::compounds`].
    pub compound: TimelineId,
    pub target: CompoundTarget,
}

/// Clip effects another editor applied, which vidcut keeps without showing
/// or playing them: the OTIO effects of a clip's picture or
/// of its sound. `clip_effects` reads, cuts and writes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Effects {
    /// The frame their keyframe times count from, on the axis of the
    /// keyframes (`Keyframe`'s `frame`): the first of the picture or sound
    /// when they were read. Keyframes stay on their frames through trims,
    /// slips and splits.
    pub from: i64,
    /// OTIO `Effect`s as read, keyframe times and fade lengths in project
    /// frames.
    pub list: Vec<Kept>,
    /// Typed metadata for each active kept effect, read once at import.
    pub items: Vec<KeptEffect>,
    /// Typed edits applied after import, replayed when OTIO is written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<EffectOp>,
}

/// Typed metadata of one kept OTIO effect, read once at import so edits
/// never open `Kept` JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeptEffect {
    /// Display name shown by `Effects::names`.
    pub name: String,
    /// Longest active head fade parameter value in project frames, or 0.
    pub head_fade: f64,
    /// Longest active video tail fade parameter value in project frames, or 0.
    pub tail_fade_video: f64,
    /// Longest active audio tail fade parameter value in project frames, or 0.
    pub tail_fade_audio: f64,
    /// Whether this effect has a video tail fade parameter.
    pub has_tail_video_param: bool,
    /// Whether this effect has an audio tail fade parameter.
    pub has_tail_audio_param: bool,
    /// Whether the effect stays active when all head and tail fades are zero.
    pub active_without_fades: bool,
    /// Whether a positive head or tail fade keeps this effect active.
    pub fade_keeps_active: bool,
    /// Whether this item is an enabled clip equalizer effect.
    pub eq_on: bool,
    /// Whether this item is a clip equalizer band effect.
    pub eq_band: bool,
    /// Whether this effect carries non-empty keyframes.
    pub has_keys: bool,
    /// SHA-256 prefix of the effect JSON with fade parameters zeroed.
    pub without_fades_hash: [u64; 2],
    /// Stretch ratios applied to this effect in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretches: Vec<f64>,
}

impl KeptEffect {
    pub(crate) fn tail_fade(&self) -> f64 {
        self.tail_fade_video.max(self.tail_fade_audio)
    }

    pub fn is_active(&self, eq_on: bool) -> bool {
        self.active_without_fades
            || (self.fade_keeps_active && (self.head_fade > 0.0 || self.tail_fade() > 0.0))
            || (eq_on && self.eq_band)
    }
}

/// A typed edit recorded against kept clip effects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EffectOp {
    /// Cut head and/or tail fades and drop effects no longer in use.
    Cut { head: bool, tail: bool },
    /// Scale keyframe times, Bezier handles, and fade lengths by `ratio`.
    Stretch { ratio: f64 },
    /// Transfer tail fades from a joined second half.
    Join { second: Box<Effects> },
}

/// A value of a clip at one of its source frames (decision D81). Before
/// the first keyframe, the value is the first one's; after the last, the
/// last one's. Between two keyframes, it follows the cubic Bezier curve
/// through the first, its Out handle, the second's In handle and the
/// second. A missing handle is on its keyframe, so without handles the
/// change is a straight line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyframe {
    /// The source frame, counted as a clip's `source_in` is, or on a clip
    /// with a speed, its frame on the retimed source, counted as the speed's
    /// `skip` is. The keyframe stays on its content through trims, slips
    /// and splits.
    pub frame: i64,
    /// The value there: the volume in dB, from -100 to 30.
    pub value: f64,
    /// The In handle, which shapes the change before the keyframe.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// The Out handle, which shapes the change after the keyframe.
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
    /// A step to the next keyframe in place of the curve. Left out for the
    /// curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<KeyStep>,
    /// A repeat: `loop` or `ping_pong` on its first keyframe, and `end` on
    /// its last. Left out on the other keyframes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<KeyRepeat>,
}

/// How a value goes from a keyframe to the next one in a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyStep {
    /// The value holds up to the frame before the next keyframe.
    In,
    /// The value is the next keyframe's from the frame after this one.
    Out,
}

/// A part of a repeat of keyframes. A repeat goes on up to the next
/// keyframe after its `end`, or to the end of the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyRepeat {
    /// From here, the curve up to the `end` plays again and again. The
    /// frame of the `end` shows the value of this keyframe.
    Loop,
    /// From here, the curve plays forward to the `end` and back again,
    /// again and again.
    PingPong,
    /// From here, the curve up to the `end` plays again and again. Each
    /// repeat adds the value of the `end` less the value of this keyframe.
    Relative,
    /// The last keyframe of a repeat.
    End,
}

/// A Bezier handle of a keyframe: a point `frames` and `value` from it.
/// An In handle is before its keyframe (`frames` at most 0), an Out handle
/// after it. The curve takes a handle no farther than the next keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Handle {
    pub frames: f64,
    pub value: f64,
}

/// A clip with the track it is on: what `edit.copy` returns and `edit.paste`
/// takes (paste puts clips back on their own tracks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackClip {
    pub track: super::TrackSlot,
    #[serde(flatten)]
    pub clip: Timed,
    /// The automation of its track over the clip, with frames from its
    /// first frame. A paste puts it under the pasted clip while Automation
    /// Follows Edit is on. Left out when there is none.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::Automation::is_empty"
    )]
    pub automation: crate::automation::Automation,
}

/// In/Out marks (timeline or source); ranges are half-open, so `out` is the
/// first frame after the marked range. With split marks, `in` and `out` are
/// the video marks, and `audio` has the audio marks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marks {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
    /// The audio In and Out of split marks. Left out when the audio has the
    /// marks of the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<MarkPair>,
}

/// An In and an Out; `out` is the first frame after the range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarkPair {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
}

/// One part of a clip for split marks: its picture or its sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MarkPart {
    Video,
    Audio,
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none() && self.audio.is_none()
    }

    pub fn video(&self) -> MarkPair {
        MarkPair {
            mark_in: self.mark_in,
            mark_out: self.mark_out,
        }
    }

    pub fn audio(&self) -> MarkPair {
        self.audio.unwrap_or(self.video())
    }

    pub fn of(&self, part: MarkPart) -> MarkPair {
        match part {
            MarkPart::Video => self.video(),
            MarkPart::Audio => self.audio(),
        }
    }

    pub fn with(
        &self,
        part: Option<MarkPart>,
        mark_in: Option<Option<i64>>,
        mark_out: Option<Option<i64>>,
    ) -> Marks {
        let mut pairs = [
            (MarkPart::Video, self.video()),
            (MarkPart::Audio, self.audio()),
        ];
        for (kind, pair) in &mut pairs {
            if part.is_none_or(|x| x == *kind) {
                pair.mark_in = mark_in.unwrap_or(pair.mark_in);
                pair.mark_out = mark_out.unwrap_or(pair.mark_out);
            }
        }
        let [(_, v), (_, a)] = pairs;
        Marks {
            mark_in: v.mark_in,
            mark_out: v.mark_out,
            audio: (a != v).then_some(a),
        }
    }

    pub fn within(&self, (a, b): (i64, i64)) -> Marks {
        let cut = |m: MarkPair| MarkPair {
            mark_in: m.mark_in.filter(|i| (a..b).contains(i)).map(|i| i - a),
            mark_out: m.mark_out.filter(|o| *o > a && *o <= b).map(|o| o - a),
        };
        let MarkPair { mark_in, mark_out } = cut(self.video());
        Marks {
            mark_in,
            mark_out,
            audio: self.audio.map(cut),
        }
    }

    pub fn span(&self) -> MarkPair {
        let (v, a) = (self.video(), self.audio());
        MarkPair {
            mark_in: v.mark_in.into_iter().chain(a.mark_in).min(),
            mark_out: v.mark_out.into_iter().chain(a.mark_out).max(),
        }
    }
}

/// Source Tape In/Out (decision D17). `in` and `out` are tape frames of
/// `order` (the media ids in tape order when the marks were set). The range
/// is half-open, so `out` is the first frame after it (D16).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeMarks {
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
    /// Media ids in the tape order these frames refer to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<MediaId>,
}

impl TapeMarks {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    pub id: MarkerId,
    pub at: i64,
    /// Length in frames: one, unless set or imported (spec D40). The
    /// timeline shows a marker as a point either way.
    #[serde(default = "one_frame", skip_serializing_if = "is_one_frame")]
    pub duration: i64,
    pub name: String,
    pub color: String,
    pub note: String,
    /// Keywords attached to this marker. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

fn one_frame() -> i64 {
    1
}

fn is_one_frame(frames: &i64) -> bool {
    *frames == 1
}

impl<C, R, S> Track<C, R, S> {
    pub fn heard_pan(&self) -> f64 {
        if self.pan_on { self.pan } else { 0.0 }
    }

    pub fn has_sound(&self) -> bool {
        self.kind == TrackKind::Audio
    }

    pub fn in_mix(&self, muted: bool, vca: VcaLevel, any_solo: bool) -> bool {
        !(muted || vca.muted) && (self.solo || vca.solo || self.solo_safe || !any_solo)
    }

    pub fn with_rows<D>(self, clips: D, layers: Vec<D>) -> (Track<D, R, S>, C, Vec<C>) {
        let head = Track {
            clips,
            layers,
            id: self.id,
            kind: self.kind,
            locked: self.locked,
            muted: self.muted,
            solo: self.solo,
            solo_safe: self.solo_safe,
            volume_db: self.volume_db,
            voice_isolation: self.voice_isolation,
            dialogue_leveler: self.dialogue_leveler,
            duck: self.duck,
            inserts: self.inserts,
            effects_in: self.effects_in,
            effects_order: self.effects_order,
            trim_db: self.trim_db,
            polarity: self.polarity,
            equalizer: self.equalizer,
            dynamics: self.dynamics,
            pan: self.pan,
            pan_on: self.pan_on,
            video_enabled: self.video_enabled,
            format: self.format,
            outputs: self.outputs,
            sends: self.sends,
            vca: self.vca,
            automation: self.automation,
            automation_armed: self.automation_armed,
            name: self.name,
            sync_lock: self.sync_lock,
            auto_select: self.auto_select,
            color: self.color,
            position_lock: self.position_lock,
            transitions: self.transitions,
            render_cache: self.render_cache,
            monitor: self.monitor,
            adc: self.adc,
        };
        (head, self.clips, self.layers)
    }

    pub fn with_refs<T, U>(
        self,
        id: T,
        duck: Option<Duck<T>>,
        dynamics: Option<TrackDynamics<U>>,
    ) -> Track<C, T, U> {
        Track {
            id,
            kind: self.kind,
            clips: self.clips,
            layers: self.layers,
            locked: self.locked,
            muted: self.muted,
            solo: self.solo,
            solo_safe: self.solo_safe,
            volume_db: self.volume_db,
            voice_isolation: self.voice_isolation,
            dialogue_leveler: self.dialogue_leveler,
            duck,
            inserts: self.inserts,
            effects_in: self.effects_in,
            effects_order: self.effects_order,
            trim_db: self.trim_db,
            polarity: self.polarity,
            equalizer: self.equalizer,
            dynamics,
            pan: self.pan,
            pan_on: self.pan_on,
            video_enabled: self.video_enabled,
            format: self.format,
            outputs: self.outputs,
            sends: self.sends,
            vca: self.vca,
            automation: self.automation,
            automation_armed: self.automation_armed,
            name: self.name,
            sync_lock: self.sync_lock,
            auto_select: self.auto_select,
            color: self.color,
            position_lock: self.position_lock,
            transitions: self.transitions,
            render_cache: self.render_cache,
            monitor: self.monitor,
            adc: self.adc,
        }
    }
}

impl<R, S> Track<SharedVec<Timed>, R, S> {
    pub fn new(id: R, kind: TrackKind) -> Self {
        Self {
            id,
            kind,
            clips: SharedVec::new(),
            layers: Vec::new(),
            locked: false,
            muted: false,
            solo: false,
            solo_safe: false,
            volume_db: 0.0,
            voice_isolation: None,
            dialogue_leveler: None,
            duck: None,
            inserts: Vec::new(),
            effects_in: true,
            effects_order: EffectsOrder::FxDyEq,
            trim_db: 0.0,
            polarity: false,
            dynamics: None,
            equalizer: None,
            pan: 0.0,
            pan_on: true,
            video_enabled: true,
            format: TrackFormat::Stereo,
            outputs: first_bus(),
            sends: Vec::new(),
            vca: None,
            automation: crate::automation::Automation::default(),
            automation_armed: false,
            name: None,
            sync_lock: true,
            auto_select: true,
            color: None,
            position_lock: false,
            transitions: Transitions::default(),
            render_cache: true,
            monitor: false,
            adc: true,
        }
    }
}

impl Track {
    pub fn sort(&mut self) {
        for row in std::iter::once(&mut self.clips).chain(&mut self.layers) {
            row.sort_by_key(|c| c.start);
        }
    }

    pub(crate) fn every_clip(&self) -> impl Iterator<Item = &Timed> {
        self.clips
            .iter()
            .chain(self.layers.iter().flat_map(|l| l.iter()))
    }

    pub fn every_clip_mut(&mut self) -> impl Iterator<Item = &mut Timed> {
        self.clips
            .iter_mut()
            .chain(self.layers.iter_mut().flat_map(|l| l.iter_mut()))
    }

    pub fn has_clips(&self) -> bool {
        self.every_clip().next().is_some()
    }
}
