use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{BusId, MediaId, VcaId};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::TrackDynamicsSet;
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::defaults::yes;
use crate::types::{TrackOrBusRef, TrackOrVcaRef, TrackRef};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SpeakersAssign {
    pub media: MediaId,
    #[serde(default)]
    pub stream: u32,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub person: Option<String>,
}

impl SpeakersAssign {
    pub fn new(media: MediaId, start: f64, end: f64) -> Self {
        Self {
            media,
            stream: 0,
            start,
            end,
            person: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SpeakersMatch {
    /// Match only these pool items' speakers; without it, every
    /// transcribed item with speakers.
    #[serde(default)]
    pub media: Option<OneOrMany<MediaId>>,
    /// Minimum cosine similarity (0 to 1) required to match two voices.
    #[serde(default)]
    pub threshold: Option<f32>,
    /// Match against saved known voices across projects (`voices.list`).
    /// Default: true.
    #[serde(default = "yes")]
    pub known: bool,
    /// Match recurring speakers one-to-one across clips in this project.
    /// Default: true.
    #[serde(default = "yes")]
    pub clips: bool,
    /// Replace existing speaker links on the targeted media instead of
    /// keeping them.
    #[serde(default)]
    pub replace: bool,
    /// Download the voice signature model if it isn't on this computer yet.
    #[serde(default)]
    pub download: bool,
}

impl Default for SpeakersMatch {
    fn default() -> Self {
        Self {
            media: None,
            threshold: None,
            known: yes(),
            clips: yes(),
            replace: false,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct BusSet {
    /// The id of the bus (`B1`).
    pub bus: BusId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its channels, as the type of an audio track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<vidcut_project::model::TrackFormat>,
    /// The fader, in dB, from -100 to 10. -100 stands for the fader's
    /// bottom, minus infinity: the bus is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<f64>,
    /// The bus is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// The buses it outputs to (`B2`), at most 10, never itself. A bus
    /// may not reach itself through other buses. An empty list outputs
    /// to none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<BusId>>,
    /// The pan of what it gives to its outputs, from -100 (all the way
    /// left) to 100 (all the way right), as the pan of a track of its
    /// format. It does not act on its own sound or on a Mono bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// Effects In: the inserts of the bus are heard. Off, each insert
    /// keeps its settings and the sound passes as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_in: Option<bool>,
    /// Order of the inserts (`fx`) and Dynamics (`dy`) on the bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_order: Option<vidcut_project::model::EffectsOrder>,
    /// The effects on the inserts of the bus, replacing the current ones:
    /// at most 6, in the order that they run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserts: Option<Vec<vidcut_project::model::Insert>>,
    /// The bus's Dynamics: each field given replaces its own. Expander or
    /// Gate is unavailable on a bus. `{}` turns them on with each module
    /// off; null takes them off with their settings.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub dynamics: Option<Option<Box<TrackDynamicsSet>>>,
    /// The color of the bus: one of the track colors, such as `teal`.
    /// `""` puts back the usual bus color (`orange`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl BusSet {
    pub fn new(bus: BusId) -> Self {
        Self {
            bus,
            name: None,
            format: None,
            volume_db: None,
            muted: None,
            outputs: None,
            pan: None,
            effects_in: None,
            effects_order: None,
            inserts: None,
            dynamics: None,
            color: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SendAdd {
    /// The audio track (`A1`) or bus (`B1`).
    pub track: TrackOrBusRef,
    /// The bus (`B2`) or buses (`["B3", "B4"]`) that one shared send goes
    /// to.
    pub bus: OneOrMany<BusId>,
    /// The level, in dB, from -100 to 10. -100 is -inf: the send is
    /// silent. Left out, -100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_db: Option<f64>,
    /// The pan, from -100 (all the way left) to 100 (all the way
    /// right). Only a send of a Mono track or Mono bus has a pan. Left
    /// out, 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// Pre: the send takes the sound before the fader and the mute of
    /// the strip. Left out, it takes the sound after them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<bool>,
}

impl SendAdd {
    pub fn new(track: TrackOrBusRef, bus: OneOrMany<BusId>) -> Self {
        Self {
            track,
            bus,
            level_db: None,
            pan: None,
            pre: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SendSet {
    /// The audio track (`A1`) or bus (`B1`).
    pub track: TrackOrBusRef,
    /// A bus targeted by the send (`B2`). For a shared send, the change
    /// applies to all of its buses.
    pub bus: BusId,
    /// The level, in dB, from -100 to 10. -100 is -inf: the send is
    /// silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_db: Option<f64>,
    /// The pan, from -100 (all the way left) to 100 (all the way
    /// right). Only a send of a Mono track or Mono bus has a pan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// Pre: the send takes the sound before the fader and the mute of
    /// the strip. On a track, a solo of another track does not silence it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<bool>,
    /// Mute: the send is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
}

impl SendSet {
    pub fn new(track: TrackOrBusRef, bus: BusId) -> Self {
        Self {
            track,
            bus,
            level_db: None,
            pan: None,
            pre: None,
            mute: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AutomationSet {
    /// The audio track (`A1`) or VCA (`VCA1`).
    pub track: TrackOrVcaRef,
    /// The control.
    pub param: vidcut_project::automation::Param,
    /// The times of the points.
    pub at: OneOrMany<TimeSpec>,
    /// The new value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Added to each value. The fader stops at -100 and 10 dB, and
    /// the pan at -100 and 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<f64>,
    /// Moves each point the same distance on the scale of the control,
    /// as a drag of several points does: a share of the height of the
    /// scale, positive up. 1 is from the bottom to the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel: Option<f64>,
    /// The new time of the point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<TimeSpec>,
    /// Moves the points by this many frames, later when positive. A
    /// shift that puts a point before frame 0 or past a point that
    /// does not move is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<i64>,
}

impl AutomationSet {
    pub fn new(
        track: TrackOrVcaRef,
        param: vidcut_project::automation::Param,
        at: OneOrMany<TimeSpec>,
    ) -> Self {
        Self {
            track,
            param,
            at,
            value: None,
            by: None,
            travel: None,
            to: None,
            shift: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AutomationRemove {
    /// The audio track (`A1`) or VCA (`VCA1`).
    pub track: TrackOrVcaRef,
    /// The control.
    pub param: vidcut_project::automation::Param,
    /// The times of the points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<OneOrMany<TimeSpec>>,
    /// A range: its points go, its edges too, as Backspace of a range
    /// selection removes them. The line joins the points that stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<RangeSpec>,
    /// With `range`, the points after it also move back by its length,
    /// as Delete of a range selection does. The clips stay.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ripple: bool,
}

impl AutomationRemove {
    pub fn new(track: TrackOrVcaRef, param: vidcut_project::automation::Param) -> Self {
        Self {
            track,
            param,
            at: None,
            range: None,
            ripple: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AutomationTrim {
    /// The audio track (`A1`) or VCA (`VCA1`).
    pub track: TrackOrVcaRef,
    /// The control: `fader` or `pan`.
    pub param: vidcut_project::automation::Param,
    /// The range. Left out, the In and Out marks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<RangeSpec>,
    /// Added to the values in the range: dB for the fader. The fader
    /// stops at -100 and 10 dB, and the pan at -100 and 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<f64>,
    /// Moves each point in the range the same distance on the scale of
    /// the control, as a drag of the line in a range selection does: a
    /// share of the height of the scale, positive up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel: Option<f64>,
}

impl AutomationTrim {
    pub fn new(track: TrackOrVcaRef, param: vidcut_project::automation::Param) -> Self {
        Self {
            track,
            param,
            range: None,
            by: None,
            travel: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct AutomationPaste {
    /// The audio track (`A1`) or VCA (`VCA1`).
    pub track: TrackOrVcaRef,
    /// The time of the start of the copy. Left out, the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The control to write. Left out, the control that the row
    /// showed at the copy. A copy with no points of it is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<vidcut_project::automation::Param>,
    /// The copy, as `automation.copy` gives it. Left out, the GUI's
    /// clipboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<vidcut_project::automation::CopiedLine>,
    /// The frame rate that `automation` counts its frames at, as `automation.copy`
    /// returns it. Default: the rate of the timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
}

impl AutomationPaste {
    pub fn new(track: TrackOrVcaRef) -> Self {
        Self {
            track,
            at: None,
            param: None,
            automation: None,
            fps: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct VcaSet {
    /// The id of the VCA (`VCA1`).
    pub vca: VcaId,
    /// The fader, in dB, from -100 to 10. It adds to the fader of each
    /// member, and -100 adds as -100. A member is silent where the sum
    /// is -100 or less.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<f64>,
    /// Mute all its members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// Solo all its members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo: Option<bool>,
    /// The automation arm button of the VCA. With Touch off, a control of
    /// an armed VCA writes in a pass of automation recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_armed: Option<bool>,
}

impl VcaSet {
    pub fn new(vca: VcaId) -> Self {
        Self {
            vca,
            volume_db: None,
            muted: None,
            solo: None,
            automation_armed: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct VoiceoverRecord {
    /// The audio track (`A2`). The next new track is made. Left out: the
    /// unlocked audio track with the name VO, else a new track with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackRef>,
    /// Where the recording starts. Left out, the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The id of the input (`voiceover.devices`). Left out, the system's
    /// default input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The length after which the recording stops by itself. Left out, it
    /// runs until it is stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeSpec>,
    /// Record the first two channels of the input, not only the first one.
    /// An input with one channel gives one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stereo: bool,
    /// The seconds to count down before the recording starts. The input is
    /// already open then. Left out, there is no countdown.
    #[serde(default)]
    pub countdown: u8,
    /// Play the timeline without its sound during the recording.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute_timeline: bool,
    /// The name of the file, without its ending. Left out, `Voiceover`. A
    /// name that is taken gets a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The folder of the file. Left out, `voiceovers` in the project's
    /// folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct LoudnessSet {
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default)]
    pub absolute: Option<bool>,
    /// The bus of the Loudness History, as `B2`.
    #[serde(default)]
    pub history_bus: Option<BusId>,
    /// Show the curve of the integrated loudness.
    #[serde(default)]
    pub integrated: Option<bool>,
    /// Show the curve of the momentary loudness (400 ms).
    #[serde(default)]
    pub momentary: Option<bool>,
    /// Show the curve of the short-term loudness (3 s).
    #[serde(default)]
    pub short: Option<bool>,
}
