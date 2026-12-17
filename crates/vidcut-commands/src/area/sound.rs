use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{BusId, VcaId};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::TrackDynamicsSet;
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::area::Area;
use crate::defaults::yes;
use crate::types::{AutomationClear, StripRef, TrackOrBusRef, TrackOrVcaRef};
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
    SpeakersAssign {
        media: MediaId,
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
        media: Option<OneOrMany<MediaId>>,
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
    BusSet {
        /// The id of the bus (`B1`).
        bus: BusId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Its channels, as the type of an audio track.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::TrackFormat>,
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
        outputs: Option<Vec<BusId>>,
        /// The pan of what it gives to its outputs, from -100 (all the way
        /// left) to 100 (all the way right), as the pan of a track of its
        /// format. It does not act on its own sound or on a Mono bus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Effects In: the inserts of the bus are heard. Off, each insert
        /// keeps its settings and the sound passes as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effects_in: Option<bool>,
        /// Order of the inserts (`fx`) and Dynamics (`dy`) on the bus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effects_order: Option<vidcut_project::model::EffectsOrder>,
        /// The effects on the inserts of the bus, replacing the current ones:
        /// at most 6, in the order that they run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inserts: Option<Vec<vidcut_project::model::Insert>>,
        /// The bus's Dynamics: each field given replaces its own. Expander or
        /// Gate is unavailable on a bus. `{}` turns them on with each module
        /// off; null takes them off with their settings.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dynamics: Option<Option<Box<TrackDynamicsSet>>>,
        /// The color of the bus: one of the track colors, such as `teal`.
        /// `""` puts back the usual bus color (`orange`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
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
    SendAdd {
        /// The audio track (`A1`) or bus (`B1`).
        track: TrackOrBusRef,
        /// The bus (`B2`) or buses (`["B3", "B4"]`) that one shared send goes
        /// to.
        bus: OneOrMany<BusId>,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent. Left out, -100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track or Mono bus has a pan. Left
        /// out, 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the strip. Left out, it takes the sound after them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
    },
    /// Change a Bus Send of an audio track (`A1`) or bus (`B1`): its level,
    /// its pan, Pre and Mute.
    #[serde(rename = "send.set")]
    SendSet {
        /// The audio track (`A1`) or bus (`B1`).
        track: TrackOrBusRef,
        /// A bus targeted by the send (`B2`). For a shared send, the change
        /// applies to all of its buses.
        bus: BusId,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track or Mono bus has a pan.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the strip. On a track, a solo of another track does not silence it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
        /// Mute: the send is silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mute: Option<bool>,
    },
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
    AutomationSet {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
        /// The control.
        param: vidcut_project::automation::Param,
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
    /// Remove points of automation of an audio track or VCA: those at the
    /// times `at`, those in `range`, or all points of the control. Without
    /// points, the control has its own value again.
    #[serde(rename = "automation.remove")]
    AutomationRemove {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
        /// The control.
        param: vidcut_project::automation::Param,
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
    AutomationTrim {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
        /// The control: `fader` or `pan`.
        param: vidcut_project::automation::Param,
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
    AutomationPaste {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: TrackOrVcaRef,
        /// The time of the start of the copy. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The control to write. Left out, the control that the row
        /// showed at the copy. A copy with no points of it is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        param: Option<vidcut_project::automation::Param>,
        /// The copy, as `automation.copy` gives it. Left out, the GUI's
        /// clipboard.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation: Option<vidcut_project::automation::CopiedLine>,
        /// The frame rate that `automation` counts its frames at, as `automation.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
    },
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
    VcaSet {
        /// The id of the VCA (`VCA1`).
        vca: VcaId,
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
        /// The automation arm button of the VCA. With Touch off, a control of
        /// an armed VCA writes in a pass of automation recording.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation_armed: Option<bool>,
    },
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
}

impl Area for SoundCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::SpeakersList {} => "speakers.list",
            Self::SpeakersSet { .. } => "speakers.set",
            Self::SpeakersJoin { .. } => "speakers.join",
            Self::SpeakersLink { .. } => "speakers.link",
            Self::SpeakersAssign { .. } => "speakers.assign",
            Self::SpeakersMatch { .. } => "speakers.match",
            Self::SpeakersReset {} => "speakers.reset",
            Self::BusList {} => "bus.list",
            Self::BusAdd { .. } => "bus.add",
            Self::BusSet { .. } => "bus.set",
            Self::BusRemove { .. } => "bus.remove",
            Self::SendAdd { .. } => "send.add",
            Self::SendSet { .. } => "send.set",
            Self::SendRemove { .. } => "send.remove",
            Self::AutomationList { .. } => "automation.list",
            Self::AutomationButton { .. } => "automation.button",
            Self::AutomationAdd { .. } => "automation.add",
            Self::AutomationSet { .. } => "automation.set",
            Self::AutomationRemove { .. } => "automation.remove",
            Self::AutomationNudge { .. } => "automation.nudge",
            Self::AutomationTrim { .. } => "automation.trim",
            Self::AutomationDraw { .. } => "automation.draw",
            Self::AutomationCopy { .. } => "automation.copy",
            Self::AutomationCut { .. } => "automation.cut",
            Self::AutomationPaste { .. } => "automation.paste",
            Self::AutomationRecord { .. } => "automation.record",
            Self::AutomationClear { .. } => "automation.clear",
            Self::VcaList {} => "vca.list",
            Self::VcaAssign { .. } => "vca.assign",
            Self::VcaSet { .. } => "vca.set",
            Self::DynamicsPresetsList {} => "dynamics.presets.list",
            Self::DynamicsPresetsSave { .. } => "dynamics.presets.save",
            Self::DynamicsPresetsDelete { .. } => "dynamics.presets.delete",
            Self::MixerPreview { .. } => "mixer.preview",
            Self::LoudnessGet {} => "loudness.get",
            Self::LoudnessSet { .. } => "loudness.set",
            Self::LoudnessReset {} => "loudness.reset",
        }
    }

    fn is_live(&self) -> bool {
        matches!(
            self,
            Self::MixerPreview { .. }
                | Self::LoudnessGet {}
                | Self::LoudnessSet { .. }
                | Self::LoudnessReset {}
        )
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::DynamicsPresetsList {}
                | Self::DynamicsPresetsSave { track: None, .. }
                | Self::DynamicsPresetsDelete { .. }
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
        )
    }
}
