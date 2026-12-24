use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{BusId, VcaId};
use vidcut_project::sound_sets::TrackDynamicsSet;
use vidcut_project::time::{RangeSpec, TimeSpec};

use crate::OneOrMany;
use crate::area::Area;
use crate::types::JobKind;
use crate::types::{
    AutomationClear, AutomationPaste, AutomationRemove, AutomationSet, AutomationTrim, BusSet,
    LoudnessSet, SendAdd, SendSet, SpeakersAssign, SpeakersMatch, StripRef, TrackOrBusRef,
    TrackOrVcaRef, VcaSet, VoiceoverRecord,
};
use vidcut_project::model::MediaId;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum SoundCommand {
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
        media: MediaId,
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
    SpeakersAssign(SpeakersAssign),
    /// Match speakers by their voice signatures against known voices across
    /// projects and one-to-one across clips in this project. Updates
    /// `speakers.links`, names, colors and unlocked subtitle cues.
    #[serde(rename = "speakers.match")]
    SpeakersMatch(SpeakersMatch),
    /// Reset Speaker Data: forget all speaker names, colors, links and word
    /// assignments in this project.
    #[serde(rename = "speakers.reset")]
    SpeakersReset {},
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
    BusSet(BusSet),
    /// Delete Bus: remove a bus of the open timeline. The tracks and buses
    /// that output to it lose that output, and the tracks and buses that send
    /// to it drop it from their sends (a shared send keeps its other buses).
    /// The other buses keep their ids. `B1` cannot be removed.
    #[serde(rename = "bus.remove")]
    BusRemove {
        /// The id of the bus (`B1`).
        bus: BusId,
    },
    /// Add a Bus Send to an audio track (`A1`) or bus (`B1`) of the open
    /// timeline: its sound to one or more buses, at one level and one pan. A
    /// strip sends to 10 buses at most, once to each bus at most, and never to
    /// itself or a bus that it outputs to. A new send is at -inf, at the
    /// middle, after the fader, not muted.
    #[serde(rename = "send.add")]
    SendAdd(SendAdd),
    /// Change a Bus Send of an audio track (`A1`) or bus (`B1`): its level,
    /// its pan, Pre and Mute.
    #[serde(rename = "send.set")]
    SendSet(SendSet),
    /// Remove a Bus Send of an audio track (`A1`) or bus (`B1`).
    #[serde(rename = "send.remove")]
    SendRemove {
        /// The audio track (`A1`) or bus (`B1`).
        track: TrackOrBusRef,
        /// A bus targeted by the send (`B2`).
        bus: BusId,
        /// True removes only `bus` from a shared send, keeping its other
        /// buses. Left out or false removes the whole send.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        only: bool,
    },
    /// The automation of the audio tracks and VCAs of the open timeline: the
    /// points of the fader, the pan and the mute of each track, and the fader
    /// and mute of each VCA, with their frames and values.
    #[serde(rename = "automation.list")]
    AutomationList {
        /// The audio track (`A1`) or VCA (`VCA1`). Left out, each audio track
        /// and each VCA.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<TrackOrVcaRef>,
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
        track: TrackOrVcaRef,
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
    AutomationSet(AutomationSet),
    /// Remove points of automation of an audio track or VCA: those at the
    /// times `at`, those in `range`, or all points of the control. Without
    /// points, the control has its own value again.
    #[serde(rename = "automation.remove")]
    AutomationRemove(AutomationRemove),
    /// Nudge a range of the automation of an audio track or VCA and the
    /// points in it, as , and . do. A point that the range gets to moves
    /// with it from the next frame. A point never lands on another point: it
    /// pushes it. The nudge stops at frame 0. Returns the moved range
    /// (`from`, `to`).
    #[serde(rename = "automation.nudge")]
    AutomationNudge {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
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
    AutomationTrim(AutomationTrim),
    /// Draw points of automation of an audio track or VCA, as the Pencil
    /// does. The points from the first to the last drawn frame go, and the
    /// drawn points take their place.
    #[serde(rename = "automation.draw")]
    AutomationDraw {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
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
        track: TrackOrVcaRef,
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
        track: TrackOrVcaRef,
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
    AutomationPaste(AutomationPaste),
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
        moves: Vec<vidcut_project::automation::Move<TrackOrVcaRef>>,
    },
    /// Clear Track Automation: remove all points of automation of an audio
    /// track or VCA.
    #[serde(rename = "automation.clear")]
    AutomationClear {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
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
        strip: StripRef,
        /// The VCA (`VCA1` to `VCA128`). Left out or null, the strip goes
        /// off its VCA. A VCA may not reach itself through other VCAs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vca: Option<VcaId>,
    },
    /// Change a VCA of the open timeline: its fader, its mute, its solo and
    /// its automation arm button.
    #[serde(rename = "vca.set")]
    VcaSet(VcaSet),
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
        track: Option<TrackOrBusRef>,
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
        strip: StripRef,
        /// The value that the fader shows: the fader of the strip with the
        /// faders of its VCAs added.
        volume_db: f64,
    },
    /// The loudness meters of the buses (ITU-R BS.1770-4, as
    /// `analyze.loudness`), while the timeline plays. `buses` has the bus
    /// that is heard first, before the monitoring mute, then the others. It
    /// is empty until the timeline is in the viewer; `analyze.loudness`
    /// measures without playing. Loudness is in LUFS, and null where there
    /// is no level (-70 LUFS or less). `momentary` (400 ms) and `short`
    /// (3 s) end at the sound heard last, and `channels` has the momentary
    /// loudness of each channel, without LFE. `true_peak` (dBTP) is the
    /// highest since the reset. `momentary_max`, `short_max`, `range` (LU)
    /// and `integrated` gather only while `running`. `target` and `scale`
    /// come from the project; LU is a value less `target`. `absolute`: the
    /// meter shows LUFS, not LU. `history`: the bus and the curves that the
    /// Loudness History shows.
    #[serde(rename = "loudness.get")]
    LoudnessGet {},
    /// Start (`running: true`) or pause (`running: false`) what the
    /// loudness meter gathers, and show it in LUFS (`absolute: true`) or in
    /// LU from the target. The other fields choose what the Loudness
    /// History of the Audio page shows (`gui.show` with
    /// `loudness_history`). Not saved. Answers what `loudness.get` does.
    #[serde(rename = "loudness.set")]
    LoudnessSet(LoudnessSet),
    /// Clear the loudness meter and the Loudness History, and stop what
    /// they gather until `loudness.set` starts it. Answers what
    /// `loudness.get` does.
    #[serde(rename = "loudness.reset")]
    LoudnessReset {},
    /// The audio inputs of this computer: each with its id, its name, and
    /// whether it is the system's default.
    #[serde(rename = "voiceover.devices")]
    VoiceoverDevices {},
    /// Record Voiceover: record an audio input to a sound file, add the file
    /// to the Media Pool, and put it on an audio track from `at`. The new
    /// clip overwrites what is there. The timeline plays from `at` while it
    /// records, and the file starts with the sound of the moment when the
    /// frame at `at` was heard. A stop during the `countdown` records
    /// nothing. Answers when the recording has stopped, by
    /// `voiceover.stop`, by `duration`, or when playback is paused or moved.
    /// `jobs.cancel` throws the recording away. Without the window nothing
    /// plays, and `at` and `duration` are needed.
    #[serde(rename = "voiceover.record")]
    VoiceoverRecord(VoiceoverRecord),
    /// Stop the voice-over that is being recorded, and keep it.
    #[serde(rename = "voiceover.stop")]
    VoiceoverStop {},
}

impl Area for SoundCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::SpeakersList {} => "speakers.list",
            Self::SpeakersSet { .. } => "speakers.set",
            Self::SpeakersJoin { .. } => "speakers.join",
            Self::SpeakersLink { .. } => "speakers.link",
            Self::SpeakersAssign(_) => "speakers.assign",
            Self::SpeakersMatch(_) => "speakers.match",
            Self::SpeakersReset {} => "speakers.reset",
            Self::BusList {} => "bus.list",
            Self::BusAdd { .. } => "bus.add",
            Self::BusSet(_) => "bus.set",
            Self::BusRemove { .. } => "bus.remove",
            Self::SendAdd(_) => "send.add",
            Self::SendSet(_) => "send.set",
            Self::SendRemove { .. } => "send.remove",
            Self::AutomationList { .. } => "automation.list",
            Self::AutomationButton { .. } => "automation.button",
            Self::AutomationAdd { .. } => "automation.add",
            Self::AutomationSet(_) => "automation.set",
            Self::AutomationRemove(_) => "automation.remove",
            Self::AutomationNudge { .. } => "automation.nudge",
            Self::AutomationTrim(_) => "automation.trim",
            Self::AutomationDraw { .. } => "automation.draw",
            Self::AutomationCopy { .. } => "automation.copy",
            Self::AutomationCut { .. } => "automation.cut",
            Self::AutomationPaste(_) => "automation.paste",
            Self::AutomationRecord { .. } => "automation.record",
            Self::AutomationClear { .. } => "automation.clear",
            Self::VcaList {} => "vca.list",
            Self::VcaAssign { .. } => "vca.assign",
            Self::VcaSet(_) => "vca.set",
            Self::DynamicsPresetsList {} => "dynamics.presets.list",
            Self::DynamicsPresetsSave { .. } => "dynamics.presets.save",
            Self::DynamicsPresetsDelete { .. } => "dynamics.presets.delete",
            Self::MixerPreview { .. } => "mixer.preview",
            Self::LoudnessGet {} => "loudness.get",
            Self::LoudnessSet(_) => "loudness.set",
            Self::LoudnessReset {} => "loudness.reset",
            Self::VoiceoverDevices {} => "voiceover.devices",
            Self::VoiceoverRecord(_) => "voiceover.record",
            Self::VoiceoverStop {} => "voiceover.stop",
        }
    }

    fn is_live(&self) -> bool {
        matches!(
            self,
            Self::MixerPreview { .. }
                | Self::LoudnessGet {}
                | Self::LoudnessSet(_)
                | Self::LoudnessReset {}
                | Self::VoiceoverStop {}
        )
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::DynamicsPresetsList {}
                | Self::DynamicsPresetsSave { track: None, .. }
                | Self::DynamicsPresetsDelete { .. }
                | Self::VoiceoverDevices {}
        )
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::SpeakersList {}
                | Self::BusList {}
                | Self::VcaList {}
                | Self::AutomationList { .. }
                | Self::AutomationCopy { .. }
                | Self::DynamicsPresetsList {}
                | Self::DynamicsPresetsSave { .. }
                | Self::DynamicsPresetsDelete { .. }
                | Self::VoiceoverDevices {}
        )
    }

    fn uses_dynamics_presets(&self) -> bool {
        match self {
            Self::BusSet(p) => p
                .dynamics
                .as_ref()
                .and_then(|d| d.as_deref())
                .is_some_and(|d| d.user_preset.is_some()),
            _ => false,
        }
    }

    fn need_job_meta(&self) -> (&'static str, JobKind) {
        match self {
            Self::SpeakersMatch(_) => ("Match Speakers", JobKind::Voices),
            Self::VoiceoverRecord(_) => ("Record Voiceover", JobKind::Voiceover),
            _ => ("Analyze", JobKind::Measure),
        }
    }

    fn is_quiet_log(&self, is_gui_origin: bool, _dry_run: bool) -> bool {
        matches!(self, Self::LoudnessGet {})
            || (is_gui_origin && matches!(self, Self::MixerPreview { .. }))
    }

    fn paths_mut(&mut self) -> Vec<&mut std::path::PathBuf> {
        match self {
            Self::VoiceoverRecord(p) => p.folder.iter_mut().collect(),
            _ => Vec::new(),
        }
    }

    fn is_speakers_match(&self) -> bool {
        matches!(self, Self::SpeakersMatch(_))
    }
}
