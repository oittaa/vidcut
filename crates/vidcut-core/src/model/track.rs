use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shared::SharedVec;
use crate::time::Rational;

use super::audio::{first_bus, is_first_bus};
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    /// Picture clips (`V1`, `V2`, …).
    Video,
    /// Sound clips (`A1`, `A2`, …).
    Audio,
}

fn is_bare(transitions: &Transitions) -> bool {
    transitions.is_empty()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "Track")]
pub struct Track<C = SharedVec<Clip>> {
    /// `V<N>` or `A<N>`, by position: video tracks count up from V1, audio
    /// tracks from A1.
    pub id: String,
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
    pub duck: Option<Duck>,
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
    pub dynamics: Option<TrackDynamics>,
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
    pub outputs: Vec<String>,
    /// The Bus Sends of an audio track, in the order made: at most 10, one
    /// to each bus at most, and none to a bus of its `outputs`. A track with
    /// no outputs is heard through its sends. Inside a compound clip, they
    /// have no effect. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<BusSend>,
    /// The VCA of its timeline that an audio track is on (`VCA1`). Not on a
    /// track of a compound clip. Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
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

/// A compound clip definition: its tracks, markers and format live here once,
/// and clips on timelines refer to it by `id` (`Clip::compound`).
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct Compound {
    /// `k<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The bin it is in (a path from [`Project::bins`]); empty: the top level.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// Removed from the Media tab while clips still refer to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// OTIO `Sequence ID` for interchange with other editors.
    pub sequence_id: String,
    /// The frame rate that its tracks count at: the rate of the timeline
    /// where it was made.
    pub fps: Rational,
    /// Count drop-frame timecode (`01:00:00;00`) at 29.97, 59.94 and 119.88.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// Starting timecode, as frames from 00:00:00:00 at `fps` / `drop_frame`.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start_tc: i64,
    /// Its length in frames at `fps`.
    pub frames: i64,
    /// The tracks inside it (video and audio, frames from 0 at `fps`).
    /// Empty while checked out as the active open sheet, or while offline.
    #[serde(default, skip_serializing_if = "Tracks::is_empty")]
    pub tracks: Tracks,
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    /// Timeline markers inside the compound clip. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: SharedVec<Marker>,
    /// Preserved OTIO `Stack` from an imported file (foreign metadata, or
    /// full contents while media are offline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_otio: Option<Kept>,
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
pub(super) struct CompoundOut<'a> {
    id: &'a str,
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
    #[serde(skip_serializing_if = "Tracks::is_empty")]
    tracks: &'a Tracks,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_otio: Option<&'a Kept>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(skip_serializing_if = "MulticamAudio::is_source")]
    multicam_audio: MulticamAudio,
}

impl<'a> CompoundOut<'a> {
    pub(super) fn of(k: &'a Compound, s: Sheet<'a>) -> Self {
        Self {
            id: &k.id,
            name: &k.name,
            bin: &k.bin,
            removed: k.removed,
            sequence_id: &k.sequence_id,
            fps: k.fps,
            drop_frame: k.drop_frame,
            start_tc: k.start_tc,
            frames: k.frames,
            tracks: s.tracks,
            marks: s.marks,
            markers: s.markers,
            kept_otio: k.kept_otio.as_ref(),
            multicam: k.multicam,
            multicam_audio: k.multicam_audio,
        }
    }
}

impl Serialize for Compound {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        CompoundOut::of(self, self.sheet()).serialize(s)
    }
}

impl Compound {
    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        StartTimecode {
            count: self.start_tc,
            rate: self.fps,
            drop_frame: self.drop_frame,
        }
        .frames_at(fps)
    }

    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &[],
        }
    }

    pub fn has_picture(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| t.kind == TrackKind::Video && t.clips.iter().any(|c| c.video))
    }

    pub fn has_sound(&self) -> bool {
        self.tracks
            .every_clip()
            .any(|c| c.audio.is_some() || c.is_sound_block())
    }
}

/// Where an open compound clip writes its edits back when closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompoundTarget {
    Clip { clip: String },
    Pooled { compound: String },
}

impl CompoundTarget {
    pub fn key(&self) -> String {
        match self {
            Self::Clip { clip } => format!("clip:{clip}"),
            Self::Pooled { compound } => format!("pooled:{compound}"),
        }
    }
}

/// One open compound clip, outermost first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenCompound {
    /// The compound definition in [`Project::compounds`].
    pub compound: String,
    pub target: CompoundTarget,
}

/// Clip effects another editor applied, which vidcut keeps without showing
/// or playing them: the OTIO effects of a clip's picture or
/// of its sound. `otio::effects` reads, cuts and writes them.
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
}

/// A value of a clip at one of its source frames (decision D81). Before
/// the first keyframe, the value is the first one's; after the last, the
/// last one's. Between two keyframes, it follows the cubic Bezier curve
/// through the first, its Out handle, the second's In handle and the
/// second. A missing handle is on its keyframe, so without handles the
/// change is a straight line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    pub track: String,
    #[serde(flatten)]
    pub clip: Clip,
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
    pub order: Vec<String>,
}

impl TapeMarks {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    /// `k<N>`, never reused.
    pub id: String,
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

impl<C> Track<C> {
    pub fn heard_pan(&self) -> f64 {
        if self.pan_on { self.pan } else { 0.0 }
    }

    pub fn number(&self) -> usize {
        self.id[1..].parse().unwrap_or(1)
    }

    pub fn has_sound(&self) -> bool {
        self.kind == TrackKind::Audio
    }

    pub fn in_mix(&self, muted: bool, vca: VcaLevel, any_solo: bool) -> bool {
        !(muted || vca.muted) && (self.solo || vca.solo || self.solo_safe || !any_solo)
    }

    pub(super) fn with_rows<D>(self, clips: D, layers: Vec<D>) -> (Track<D>, C, Vec<C>) {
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
}

impl Track {
    pub fn new(id: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id: id.into(),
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

    pub fn end(&self) -> i64 {
        self.every_clip().map(Clip::end).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.iter().position(|c| c.start <= t && t < c.end())
    }

    pub fn edit_points(&self) -> Vec<i64> {
        let mut points: Vec<i64> = std::iter::once(0)
            .chain(self.clips.iter().flat_map(|c| [c.start, c.end()]))
            .collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    pub fn sort(&mut self) {
        for row in std::iter::once(&mut self.clips).chain(&mut self.layers) {
            row.sort_by_key(|c| c.start);
        }
    }

    pub fn every_clip(&self) -> impl Iterator<Item = &Clip> {
        self.clips
            .iter()
            .chain(self.layers.iter().flat_map(|l| l.iter()))
    }

    pub fn every_clip_mut(&mut self) -> impl Iterator<Item = &mut Clip> {
        self.clips
            .iter_mut()
            .chain(self.layers.iter_mut().flat_map(|l| l.iter_mut()))
    }

    pub fn has_clips(&self) -> bool {
        self.every_clip().next().is_some()
    }

    pub fn layer_of(&self, id: &str) -> Option<(usize, usize)> {
        self.layers
            .iter()
            .enumerate()
            .find_map(|(k, l)| l.iter().position(|c| c.id == id).map(|ci| (k, ci)))
    }
}
