use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{ClipId, MarkerId, MediaId, StillId, SubtitleStyle};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::{
    DialogueLevelerSet, DuckSet, TrackDynamicsSet, TrackEqualizerSet,
};
use vidcut_project::time::{RangeSpec, TimeSpec};
use vidcut_settings::preferences::IndexColumn;

use crate::OneOrMany;
use crate::defaults::{
    boring_length, jump_length, one, smart_switch_delay, smart_switch_min_duration, yes,
};
use crate::types::{
    AnyTrackRef, ClipRef, CueRef, ImportMode, IndexFilter, NewTrack, SmartSwitchFrequency,
    SmartSwitchQuality, SmartSwitchTracks, TrackRef, TrimSide,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MulticamCreate {
    pub media: OneOrMany<MediaId>,
    /// `timecode`, `in`, `out`, `sound` or `marker`, as in
    /// `multicam.layout`.
    #[serde(default)]
    pub sync: vidcut_project::model::AngleSync,
    /// Default: `Media Sync` with the date and the time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Into this bin (default: the top level).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    /// The rows by hand, as `multicam.set` takes them. A file of `media`
    /// that no row names is not in the group, and `dropped` lists it. The
    /// group then starts at 01:00:00:00, and `sync` plays no part. With
    /// none, `sync` works out the rows, and a row with a file that it lines
    /// up is `locked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<vidcut_project::model::GroupRow>>,
}

impl MulticamCreate {
    pub fn new(media: OneOrMany<MediaId>) -> Self {
        Self {
            media,
            sync: vidcut_project::model::AngleSync::default(),
            name: None,
            bin: None,
            rows: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MulticamClip {
    pub media: OneOrMany<MediaId>,
    /// `timecode`, `in`, `out`, `sound` or `marker`, as in
    /// `multicam.layout`.
    #[serde(default)]
    pub sync: vidcut_project::model::AngleSync,
    /// Use each whole file. Its marks only line it up.
    #[serde(default)]
    pub full_extents: bool,
    /// Default: `Multicam Clip` and a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Into this bin (default: the top level).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    /// How the audio tracks of the multicam clip map onto a timeline:
    /// `source` (default), `reference`, `adaptive` or `all`.
    #[serde(default)]
    pub audio: vidcut_project::model::MulticamAudio,
}

impl MulticamClip {
    pub fn new(media: OneOrMany<MediaId>) -> Self {
        Self {
            media,
            sync: vidcut_project::model::AngleSync::default(),
            full_extents: false,
            name: None,
            bin: None,
            audio: vidcut_project::model::MulticamAudio::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MulticamSmartSwitch {
    /// Target multicam clip(s). Without `clips`, uses the multicam clip at
    /// `at` (default: playhead).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipRef>,
    /// Without `clips`. Default: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// Shortest allowed edit segment in seconds, from 0.5 to 10.0.
    /// Default: 1.0.
    #[serde(default = "smart_switch_min_duration")]
    pub min_duration: f64,
    /// Delay after a speaker change before cutting, in seconds, from 0.0
    /// to 2.0. Default: 0.3.
    #[serde(default = "smart_switch_delay")]
    pub delay: f64,
    /// Automatically detect a wide angle from visual framing when
    /// `wide_angle` is unset and `audio_only` is false. Default: true.
    #[serde(default = "yes")]
    pub auto_wide: bool,
    /// Explicit wide angle name, media stem without extension, or 1-based
    /// angle number. Omit or `"None"` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wide_angle: Option<String>,
    /// How often to cut to the wide angle: `low`, `medium` (default), or
    /// `high`.
    #[serde(default)]
    pub wide_frequency: SmartSwitchFrequency,
    /// Cut to the wide angle during leading intro and trailing outro
    /// silence. Default: true.
    #[serde(default = "yes")]
    pub wide_intro_outro: bool,
    /// Cut to the wide angle during silence between speakers. Default:
    /// true.
    #[serde(default = "yes")]
    pub wide_silence: bool,
    /// Which tracks to cut and switch: `both` (video and audio, default)
    /// or `video` (video only).
    #[serde(default)]
    pub switch: SmartSwitchTracks,
    /// Analysis quality: `better` (default) or `faster`.
    #[serde(default)]
    pub quality: SmartSwitchQuality,
    /// Audio-only fast analysis, skipping face detection and overriding
    /// `auto_wide`. Default: false.
    #[serde(default)]
    pub audio_only: bool,
    /// Download the face detection model if missing when `audio_only` is
    /// false. Default: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub download: bool,
}

impl Default for MulticamSmartSwitch {
    fn default() -> Self {
        Self {
            clips: Vec::new(),
            at: None,
            min_duration: smart_switch_min_duration(),
            delay: smart_switch_delay(),
            auto_wide: yes(),
            wide_angle: None,
            wide_frequency: SmartSwitchFrequency::default(),
            wide_intro_outro: yes(),
            wide_silence: yes(),
            switch: SmartSwitchTracks::default(),
            quality: SmartSwitchQuality::default(),
            audio_only: false,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TimelineBoring {
    #[serde(default = "boring_length")]
    pub boring: TimeSpec,
    #[serde(default = "jump_length")]
    pub jump: TimeSpec,
}

impl Default for TimelineBoring {
    fn default() -> Self {
        Self {
            boring: boring_length(),
            jump: jump_length(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TimelineImport {
    /// The `.otio`, `.otioz` or `.otiod` file, read by the process that
    /// runs the request.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// The OTIO document itself, instead of `path`.
    #[serde(default)]
    pub otio: Option<serde_json::Value>,
    #[serde(default)]
    pub mode: ImportMode,
    /// With `new`, the bin of the new timeline. Default: the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    /// With `new`, the name of the new timeline. Default: the file's
    /// name. A name that another timeline has is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Directories to look in, by file name, for media missing at its path.
    #[serde(default)]
    pub search: Vec<PathBuf>,
    /// Where an `.otioz` bundle's media are unpacked (default: a folder
    /// named after the bundle, next to it). A dry run doesn't unpack.
    #[serde(default)]
    pub unpack: Option<PathBuf>,
    /// Decompose the compound clips it holds, and those they hold, into
    /// their clips (`edit.decompose`).
    #[serde(default)]
    pub flatten: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TrackAdd {
    pub kind: NewTrack,
    /// How many at once: 0 to 99 video tracks, 0 to 999 audio tracks, or
    /// at least 1 subtitle track.
    #[serde(default = "one")]
    pub count: u32,
}

impl TrackAdd {
    pub fn new(kind: NewTrack) -> Self {
        Self { kind, count: one() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TrackSet {
    pub track: AnyTrackRef,
    #[serde(default)]
    pub locked: Option<bool>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub solo: Option<bool>,
    /// Solo Safe: the track is heard also while other tracks are
    /// soloed.
    #[serde(default)]
    pub solo_safe: Option<bool>,
    /// Exclusive Solo: with `solo: true`, each other track that is not
    /// Solo Safe loses its solo.
    #[serde(default)]
    pub exclusive: bool,
    /// The fader, in dB, from -100 to 10. -100 stands for the fader's
    /// bottom, minus infinity: the track is silent in playback and
    /// export.
    #[serde(default)]
    pub volume_db: Option<f64>,
    /// Voice Isolation's Amount, from 0 to 100: that much of the voice
    /// the model hears in the sound of the track's clips
    /// that have none of their own, mixed with the rest of it. At 0 the
    /// sound equals the source, and the model does not run. Given alone,
    /// it also turns the switch on. The model runs on this computer and
    /// is downloaded once, when `download` allows it.
    #[serde(default)]
    pub voice_isolation: Option<f64>,
    /// Voice Isolation's switch. Off keeps the Amount, and on brings it
    /// back. The first time on, the Amount is 100.
    #[serde(default)]
    pub voice_isolation_on: Option<bool>,
    /// The Dialogue Leveler, on the mix of the track's clips, before its
    /// Dynamics: each field given replaces its own, and null takes it
    /// off with its settings. `{"on": true}` turns it on, and
    /// `{"on": false}` turns it off and keeps its settings. It needs a
    /// track of one or two channels.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub dialogue_leveler: Option<Option<DialogueLevelerSet>>,
    /// Ducking: the track dips by its Duck Amount where any of its
    /// sources is active, by speech or by sound level. Each field given
    /// replaces its own; null takes it off with its settings. `{}`
    /// turns it on with the usual values. Its source is the other audio
    /// track when there is only one; else it has none.
    /// `all_other_tracks` makes every other audio track a source.
    /// Sources not measured yet are measured first.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub duck: Option<Option<DuckSet>>,
    /// The track's Dynamics: each field given replaces its own. A track
    /// starts with none, and its sound plays as with each module off.
    /// `{}` puts on the usual ones, with each module off. null takes
    /// them off with their settings.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub dynamics: Option<Option<Box<TrackDynamicsSet>>>,
    /// The track's equalizer: each field given replaces its own. A
    /// track starts with none, and its sound plays as with the
    /// equalizer off. `{}` turns it on, flat. null takes it off with
    /// the usual values.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub equalizer: Option<Option<TrackEqualizerSet>>,
    /// The pan, after the equalizer and before the fader, from -100
    /// (all the way left) to 100 (all the way right). A value past an
    /// end is set to that end. The pan of each clip adds to it, and the
    /// sum stops at the ends.
    #[serde(default)]
    pub pan: Option<f64>,
    /// The switch of the pan. Off keeps the pan, and the sound plays as
    /// at 0.
    #[serde(default)]
    pub pan_on: Option<bool>,
    /// Change Track Type: the channels of an audio track. Its clips keep
    /// their channels. The track plays the first ones of each clip, as
    /// many as it has.
    #[serde(default)]
    pub format: Option<vidcut_project::model::TrackFormat>,
    /// Bus Outputs: the buses of the open timeline that an audio track
    /// outputs to (`B1`), at most 10. An empty list outputs to none,
    /// and the track is heard only through its sends.
    #[serde(default)]
    pub outputs: Option<Vec<vidcut_project::model::BusId>>,
    /// Effects In: the inserts of an audio track are heard. Off, each
    /// one keeps its settings, and the sound passes as it is.
    #[serde(default)]
    pub effects_in: Option<bool>,
    /// Order of the inserts (`fx`), Dynamics (`dy`) and equalizer (`eq`)
    /// on an audio track (`fx_dy_eq`, `fx_eq_dy`, `dy_eq_fx`, `dy_fx_eq`,
    /// `eq_dy_fx`, `eq_fx_dy`).
    #[serde(default)]
    pub effects_order: Option<vidcut_project::model::EffectsOrder>,
    /// Input Trim gain of an audio track, in dB, from -18 to 24. Runs
    /// after Dialogue Leveler and before inserts, Dynamics and equalizer.
    #[serde(default)]
    pub trim_db: Option<f64>,
    /// Input Polarity invert (`Ø`) of an audio track. Runs with Trim.
    #[serde(default)]
    pub polarity: Option<bool>,
    /// The effects on the inserts of an audio track, in place of the
    /// ones it has: at most 6, in the order that they run.
    #[serde(default)]
    pub inserts: Option<Vec<vidcut_project::model::Insert>>,
    /// The automation arm button of an audio track. With Touch off, a
    /// control of an armed track writes in a pass of automation
    /// recording, as in Latch.
    #[serde(default)]
    pub automation_armed: Option<bool>,
    /// Download what this computer doesn't have yet: Voice Isolation's
    /// model, or the speech detector of ducking by speech, each checked
    /// against its SHA-256. Without it, a missing file is an error that
    /// says what would be downloaded.
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub video_enabled: Option<bool>,
    /// Off, the render cache's User mode renders none of the video
    /// track's speed changes, Retime Processes, transitions, opacity
    /// and composite modes.
    #[serde(default)]
    pub render_cache: Option<bool>,
    /// Empty string clears the name.
    #[serde(default)]
    pub name: Option<String>,
    /// Sync Lock: the track moves with the ripple of an edit on another
    /// track.
    #[serde(default)]
    pub sync_lock: Option<bool>,
    /// Auto Select: the edits of the timeline take the track in. An
    /// insert or a delete with `across` leaves a track as it is when its
    /// Sync Lock and its Auto Select are both off and the edit has no
    /// clip on it.
    #[serde(default)]
    pub auto_select: Option<bool>,
    /// The color of the track header: orange, apricot, yellow, lime,
    /// olive, green, teal, navy, blue, purple, violet, pink, tan or
    /// beige. Empty string gives the default color back: blue for a
    /// video track, green for an audio track.
    #[serde(default)]
    pub color: Option<String>,
    /// Position Lock of this track: an edit that moves its clips left,
    /// right or to another track, or that ripples it, is refused. A
    /// delete with `across` lifts.
    #[serde(default)]
    pub position_lock: Option<bool>,
    /// Monitor: show this audio track in the Monitor source list.
    #[serde(default)]
    pub monitor: Option<bool>,
    /// Automatic Delay Compensation: align latency of this audio track's
    /// inserts in playback and export.
    #[serde(default)]
    pub adc: Option<bool>,
    /// A subtitle track's cues show in the viewer. Showing one hides the
    /// others.
    #[serde(default)]
    pub shown: Option<bool>,
    /// A subtitle track's destination control (ST1, ST2, …). A paste of
    /// cues uses the tracks that have it on.
    #[serde(default)]
    pub destination: Option<bool>,
    /// A subtitle track's language, as a code such as `en` or `pt-BR`.
    /// Empty string clears it.
    #[serde(default)]
    pub language: Option<String>,
    /// A subtitle track's look, burned in and written to an IMSC1 file.
    /// Replaces the track's style; a field left out goes back to the
    /// usual look. `font` is a family name. `size` is the text height
    /// as a fraction of the picture height (from 1/1080 to 400/1080).
    /// Colors are `#rrggbb`, `#rgb` or a name such as `yellow`.
    /// `outline` is a color, a `size` in pixels of the timeline from 0
    /// to 16 (`0` draws none), and `outside`, true to leave the letters
    /// whole. `background` is a color
    /// and an `opacity` from 0 to 1 (`0` draws no box). `margin` is the
    /// inset from the left and right, and from the top or bottom, as a
    /// fraction of the picture (from 0 up to but not including 1/2).
    /// `bold` takes the
    /// font's bold face; `case` draws every letter `upper` or `lower`.
    /// `shadow` is a title's drop shadow. In `background` or `shadow`,
    /// `off` true draws none and keeps the values. `words` shows the words as
    /// they are spoken, by the cues' word times: `show` (`highlight`,
    /// `reveal` or `word`), the spoken word's `color`, and its `pop`,
    /// how large it starts, from 1 to 2.
    #[serde(default)]
    pub style: Option<SubtitleStyle>,
    /// A subtitle look's name, built in or yours (`looks.list`), whose
    /// style replaces the track's. Not with `style`.
    #[serde(default)]
    pub look: Option<String>,
}

impl TrackSet {
    pub fn new(track: AnyTrackRef) -> Self {
        Self {
            track,
            locked: None,
            muted: None,
            solo: None,
            solo_safe: None,
            exclusive: false,
            volume_db: None,
            voice_isolation: None,
            voice_isolation_on: None,
            dialogue_leveler: None,
            duck: None,
            dynamics: None,
            equalizer: None,
            pan: None,
            pan_on: None,
            format: None,
            outputs: None,
            effects_in: None,
            effects_order: None,
            trim_db: None,
            polarity: None,
            inserts: None,
            automation_armed: None,
            download: false,
            video_enabled: None,
            render_cache: None,
            name: None,
            sync_lock: None,
            auto_select: None,
            color: None,
            position_lock: None,
            monitor: None,
            adc: None,
            shown: None,
            destination: None,
            language: None,
            style: None,
            look: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TimelineIndex {
    /// The rows to give. Left out: all.
    #[serde(default)]
    pub filter: IndexFilter,
    /// Only the rows of these tracks. Left out: all tracks.
    #[serde(default)]
    pub tracks: Vec<TrackRef>,
    /// The file to write: .csv or .txt.
    #[serde(default)]
    pub out: Option<PathBuf>,
    /// The columns of the file, in their order. Left out: all.
    #[serde(default)]
    pub columns: Vec<IndexColumn>,
    /// A saved Edit Index column layout name to use for `out` instead of
    /// `columns`.
    #[serde(default)]
    pub layout: Option<String>,
    /// Replace `out` when it exists.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MarkersExport {
    /// Output `.pdf` path.
    pub out: PathBuf,
    /// Only markers of this color. Left out: all colors.
    #[serde(default)]
    pub color: Option<String>,
    /// Include clip and source markers shown on the timeline. Default on.
    #[serde(default = "yes")]
    pub clips: bool,
    /// Replace `out` when it exists.
    #[serde(default)]
    pub overwrite: bool,
}

impl MarkersExport {
    pub fn new(out: PathBuf) -> Self {
        Self {
            out,
            color: None,
            clips: yes(),
            overwrite: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MarkersAdd {
    /// A pool item: the marker goes on this source clip, and `at` is
    /// its source frame. Default: the timeline.
    #[serde(default)]
    pub media: Option<MediaId>,
    /// A timeline clip: the marker goes on this clip, and `at` is its
    /// frame on the timeline (within the clip's range).
    #[serde(default)]
    pub clip: Option<ClipId>,
    pub at: TimeSpec,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub note: String,
    /// Keywords attached to this marker.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Its length (`25f`, `1s`); one frame by default. The timeline
    /// shows it as a point; OTIO files keep it (spec D40).
    #[serde(default)]
    pub duration: Option<TimeSpec>,
}

impl MarkersAdd {
    pub fn new(at: TimeSpec) -> Self {
        Self {
            media: None,
            clip: None,
            at,
            name: String::new(),
            color: None,
            note: String::new(),
            keywords: Vec::new(),
            duration: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MarkersSet {
    pub marker: MarkerId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub keywords: Option<Vec<String>>,
    /// Its length (`25f`, `1s`).
    #[serde(default)]
    pub duration: Option<TimeSpec>,
}

impl MarkersSet {
    pub fn new(marker: MarkerId) -> Self {
        Self {
            marker,
            name: None,
            color: None,
            note: None,
            keywords: None,
            duration: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SelectionSet {
    #[serde(default)]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// Subtitle cues (`q3`, or `S1@15s`). Delete removes them, Ctrl+B
    /// splits those under the playhead.
    #[serde(default)]
    pub cues: Option<OneOrMany<CueRef>>,
    #[serde(default)]
    pub media: Option<OneOrMany<MediaId>>,
    /// The clips selected in the Thumbnail timeline of the Color and
    /// Deliver pages, in the order of the strip. The clip at the
    /// playhead is selected too, also when this list leaves it out.
    /// This selection is apart from `clips`, the selection of the
    /// timeline.
    #[serde(default)]
    pub thumbnails: Option<OneOrMany<ClipRef>>,
    /// The stills selected in the Gallery of the Color page (`s1`).
    #[serde(default)]
    pub stills: Option<OneOrMany<StillId>>,
    /// Select the edit point of `track` nearest this time, as V does
    /// at the playhead (`playhead`) and a click on an edit does.
    #[serde(default)]
    pub edit: Option<TimeSpec>,
    /// The track of `edit` (default V1; spec D36).
    #[serde(default)]
    pub track: Option<TrackRef>,
    /// What of the edit is selected: `both` (a roll, the default),
    /// `out`, `in`, or `audio`, its audio edit (the J/L handle,
    /// decision D20). Without `edit`, changes that of every selected
    /// edit.
    #[serde(default)]
    pub side: Option<TrimSide>,
    /// Add the edit to the selected edits, or take it out when it is
    /// selected, as Ctrl+click does. Goes with `edit`.
    #[serde(default)]
    pub add: bool,
    /// Deselect the timeline's clips, cues and edits first, as
    /// Ctrl+Shift+A does.
    #[serde(default)]
    pub clear: bool,
    /// Selected timeline ranges (`A..B`). Empty clears ranges.
    #[serde(default)]
    pub ranges: Option<Vec<RangeSpec>>,
}
