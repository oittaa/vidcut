use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{DuckDetect, TrackOrBusRef, TrackRef};

use crate::patch::given;

crate::patch_struct! {
    /// A change to a track's ducking: each field given replaces its own, and
    /// the rest stay as they are. A new one is on, at the usual values: Duck
    /// Amount 2.7 dB, Lookahead 15 ms, Rise Time 10 ms, Hold 150 ms, Recovery
    /// Time 750 ms, by speech, and from -40.5 dBFS by level. Its source is the
    /// other audio track when there is only one; else it has none. A value past
    /// an end of its range is set to that end.
    #[serde(deny_unknown_fields)]
    pub struct DuckSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// The audio tracks whose sound dips it (`A2`), never its own.
        sources: Vec<TrackRef>,
        /// The Duck Amount: how far it dips, in dB, from 0 to 18.
        amount_db: f64,
        /// How long before a source starts the full dip is reached, in ms,
        /// from 0 to 500.
        lookahead_ms: f64,
        /// The Rise Time: how long the gain takes to fall to the full dip, in
        /// ms, from 0 to 1000.
        rise_ms: f64,
        /// How long the full dip stays after a source stops, in ms, from 0 to
        /// 1000.
        hold_ms: f64,
        /// The Recovery Time: how long the gain takes to come back after the
        /// hold, in ms, from 0 to 1000.
        recovery_ms: f64,
        /// What makes a source active: `speech`, or `level`, its sound at or
        /// above `threshold_db`.
        detect: DuckDetect,
        /// With `level`: the peak in dBFS, after the source's clip gain and
        /// fader, from which it is active, from -96 to 0.
        threshold_db: f64,
        ;
        /// True: its sources are every other audio track. Not with `sources`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all_other_tracks: bool,
    }

    /// A change to the Dialogue Leveler of a clip or a track: each field given
    /// replaces its own, and the rest stay as they are. A clip or a track has
    /// none until it gets a change.
    /// With `on` true, a new one has the preset `allow_wider_dynamics`, its three
    /// processes on and an output gain of 2, as the Inspector's switch gives.
    /// Else a new one has that preset, its three processes off and an output
    /// gain of 0, and it is on unless `on` is false.
    #[serde(deny_unknown_fields)]
    pub struct DialogueLevelerSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// How far each of the three processes goes.
        preset: crate::model::LevelerPreset,
        /// Rides loud dialogue down.
        reduce_loud: bool,
        /// Lifts soft dialogue.
        lift_soft: bool,
        /// Lowers the sound between the lines of dialogue.
        background_reduction: bool,
        /// The output gain in dB, from 0 to 6. Only with `reduce_loud` on.
        output_gain_db: f64,
    }

    /// A change to a compressor: each field given replaces its own, and the
    /// rest stay as they are. A new one has Threshold -15 dB, Ratio 2, Knee 0,
    /// Mix 0, Attack 1.4 ms, Hold 0 and Release 93 ms. A clip's new one is on,
    /// with Makeup Gain 0. A track's new one is off.
    #[serde(deny_unknown_fields)]
    pub struct CompressorSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// The level above which it compresses, in dB, from -50 to 0.
        threshold_db: f64,
        /// The ratio of the input to the output, from 1.2 to 20.
        ratio: f64,
        /// How soft the curve is around the threshold, from 0 to 100.
        knee: f64,
        /// The share of the input in the result, from 0 to 100: 0 is all
        /// compressed sound, and 100 is the input alone.
        mix: f64,
        /// How fast it starts to compress, in ms, from 0.7 to 100.
        attack_ms: f64,
        /// How long it keeps the reduction after the attack, in ms, from 0 to
        /// 4000.
        hold_ms: f64,
        /// How fast it stops to compress, in ms, from 50 to 4000.
        release_ms: f64,
        /// A clip's gain of the compressed sound before the mix, in dB, from 0
        /// to 24. A track's compressor
        /// takes none: the Dynamics have `makeup_db`.
        makeup_db: f64,
    }

    /// A change to a track's or bus's Dynamics: each field given replaces its
    /// own, and the rest stay as they are. New ones are on, with each module
    /// off and Make Up 0 dB.
    #[serde(deny_unknown_fields)]
    pub struct TrackDynamicsSet {
        /// A named preset, applied before the other fields given. It sets every
        /// value but the Sidechain.
        preset: crate::model::DynamicsPreset,
        /// A saved user preset by name, applied before the other fields given.
        /// It sets every value but the Sidechain.
        user_preset: String,
        /// The switch. Off keeps the settings, and the sound plays without
        /// them. On brings them back.
        on: bool,
        /// The Expander or Gate, the first module.
        expander: ExpanderSet,
        /// The Compressor, after the Expander or Gate.
        compressor: CompressorSet,
        /// The Limiter, after the Compressor.
        limiter: LimiterSet,
        /// The gain after the modules, in dB, from 0 to 20.
        makeup_db: f64,
        /// The Sidechain of the Compressor: each field given replaces its own.
        sidechain: SidechainSet,
    }

    /// A change to the Sidechain of a track's or bus's Compressor.
    #[serde(deny_unknown_fields)]
    pub struct SidechainSet {
        /// On: the Compressor reads the source. On needs a source.
        on: bool,
        ;
        /// The audio track (`A2`) or, on a bus, another bus (`B2`) that the
        /// Compressor reads, never itself. null sets none and turns Sidechain
        /// off.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        source: Option<Option<TrackOrBusRef>>,
    }

    /// A change to an Expander or Gate: each field given replaces its own. A
    /// new one is an expander, off, with Threshold -35 dB, Range 18 dB, Ratio
    /// 1.1, Attack 1.4 ms, Hold 0 and Release 93 ms.
    #[serde(deny_unknown_fields)]
    pub struct ExpanderSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// A gate: it lowers the level by 4 dB for each dB below the threshold.
        /// False, an expander: by its ratio.
        gate: bool,
        /// The level below which it lowers the level, in dB, from -50 to 0.
        threshold_db: f64,
        /// The most that it lowers the level, in dB, from 0 to 60.
        range_db: f64,
        /// The expander's change of the output for each dB of the input below
        /// the threshold, in dB, from 1.1 to 3.
        ratio: f64,
        /// How fast it opens, in ms, from 0.5 to 100.
        attack_ms: f64,
        /// How long it stays open after the level falls, in ms, from 0 to 4000.
        hold_ms: f64,
        /// How fast it closes, in ms, from 50 to 4000.
        release_ms: f64,
    }

    /// A change to a Limiter: each field given replaces its own. A new one is
    /// off, with Threshold -21 dB, Attack 0.71 ms, Hold 0 and Release 93 ms.
    #[serde(deny_unknown_fields)]
    pub struct LimiterSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// The level above which it limits, in dB, from -30 to 0.
        threshold_db: f64,
        /// How fast it starts to limit, in ms, from 0.7 to 30.
        attack_ms: f64,
        /// How long it keeps the reduction after the attack, in ms, from 0 to
        /// 4000.
        hold_ms: f64,
        /// How fast it stops to limit, in ms, from 50 to 4000.
        release_ms: f64,
    }

    /// A change to a clip's Noise Reduction: each field given replaces its own,
    /// and the rest stay as they are. A new one is on: Threshold 12 dB, Attack
    /// 200 ms, Sensitivity 3 dB, Ratio 4, Frequency Smoothing 25, Time Smoothing
    /// on, Dry/Wet 100 and Level 0.
    #[serde(deny_unknown_fields)]
    pub struct NoiseReductionSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// How far above the noise a sound must be to stay, in dB, from 0 to
        /// 40. A higher value removes more.
        threshold_db: f64,
        /// How fast the noise profile follows a change, in ms, from 10 to 1000.
        attack_ms: f64,
        /// How much the noise profile is raised, in dB, from 0 to 12.
        sensitivity_db: f64,
        /// How much faster the signal profile is than the noise profile, from
        /// 1 to 10.
        ratio: f64,
        /// How much the result is smoothed across frequencies, in percent,
        /// from 0 to 100.
        frequency_smoothing: f64,
        /// Smooths the result over time.
        time_smoothing: bool,
        /// The share of the processed sound, in percent, from 0 to 100.
        dry_wet: f64,
        /// The gain before the mix with the dry sound, in dB, from -6 to 18.
        level_db: f64,
    }

    /// A change to a clip's Reverb: each field given replaces its own, and the
    /// rest stay as they are. A new one is on: a room of 4 m by 20.11 m by
    /// 12.43 m, Pre-Delay 0 ms, Reverb Time 950 ms, Distance 4 m, Brightness
    /// 50, Modulation 2, low shelves at 300 Hz and high shelves at 10000 Hz
    /// with 0 dB, Dry/Wet 100, and the three levels at 0 dB.
    #[serde(deny_unknown_fields)]
    pub struct ReverbSet {
        /// On or off. Off keeps the settings.
        on: bool,
        /// The height of the room in m, from 2 to 10.
        room_height_m: f64,
        /// The length of the room in m, from 3 to 30.
        room_length_m: f64,
        /// The width of the room in m, from 4 to 40.
        room_width_m: f64,
        /// The time added before the reflections and the reverberation, in
        /// ms, from -200 to 200.
        pre_delay_ms: f64,
        /// The decay time of the late reverberation, in ms, from 100 to 4000.
        reverb_time_ms: f64,
        /// The distance from the source to the listener, in m, from 0.01 to
        /// 30.
        distance_m: f64,
        /// How the decay time changes with the frequency, from 6 to 100.
        brightness: f64,
        /// From 0 to 100. It does not change the sound.
        modulation: f64,
        /// The low shelf of the early reflections, in Hz, from 150 to 500.
        early_low_freq_hz: f64,
        /// The high shelf of the early reflections, in Hz, from 1000 to 16000.
        early_high_freq_hz: f64,
        /// The gain of the low shelf of the early reflections, in dB, from -18
        /// to 6.
        early_low_gain_db: f64,
        /// The gain of the high shelf of the early reflections, in dB, from -18
        /// to 6.
        early_high_gain_db: f64,
        /// The low shelf of the late reverberation, in Hz, from 150 to 500.
        late_low_freq_hz: f64,
        /// The high shelf of the late reverberation, in Hz, from 1000 to 16000.
        late_high_freq_hz: f64,
        /// The gain of the low shelf of the late reverberation, in dB, from -18
        /// to 6.
        late_low_gain_db: f64,
        /// The gain of the high shelf of the late reverberation, in dB, from
        /// -18 to 6.
        late_high_gain_db: f64,
        /// The share of the processed sound, in percent, from 0 to 100.
        dry_wet: f64,
        /// The level of the direct sound, in dB, from -42.4 (off) to 6.02.
        direct_db: f64,
        /// The level of the early reflections, in dB, from -42.4 (off) to 6.02.
        early_db: f64,
        /// The level of the late reverberation, in dB, from -42.4 (off) to 6.02.
        late_db: f64,
    }

    /// A change to an audio plugin on a clip or a track insert.
    pub struct AudioPluginSet {
        /// Switch of the plugin. Off keeps its parameters and state.
        on: bool,
        /// Catalog id or name of the plugin when replacing an insert with
        /// `effect: plugin`.
        id: String,
        /// Format (`vst3`, `au` or `clap`) when replacing an insert by id
        /// without a catalog match.
        format: crate::model::PluginFormat,
        /// Display name of the plugin.
        name: String,
        /// Base64-encoded binary plugin state. An empty string clears saved
        /// state.
        state: String,
        ;
        /// Parameter values to update, keyed by parameter id. VST3 uses
        /// normalized `0..1` values; Audio Units and CLAP use `min..max`.
        #[serde(
            default,
            skip_serializing_if = "BTreeMap::is_empty",
            with = "crate::model::u32_map"
        )]
        #[schemars(with = "BTreeMap<u32, f64>")]
        params: BTreeMap<u32, f64>,
        /// Reset parameters and clear saved binary state before applying other
        /// fields.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
    }
}

crate::patch_struct! {
    default:
    /// A change to a clip's equalizer: each field given replaces its own, and
    /// the rest stay as they are. A new one is flat, and on unless `on` is
    /// false. Band 1 is a `hi_pass` at 97 Hz and band 6 a `lo_pass` at
    /// 19000 Hz, both off. Band 2 is a `lo_shelf` at 117 Hz, bands 3 and 4 are
    /// `bell` filters at 239 and 1200 Hz, and band 5 is a `hi_shelf` at
    /// 6000 Hz.
    /// A fade of a clip's sound: each field given replaces its own. A new fade
    /// needs `frames`, and its curve starts as a straight line.
    #[derive(Copy)]
    #[serde(deny_unknown_fields)]
    pub struct SoundFadeSet {
        /// The length in frames from the edge of the clip, more than 0.
        frames: f64,
        /// X-Level, from -120 to -10. -60 at an X-Point of 50 is a straight
        /// line.
        x_level: f64,
        /// X-Point, in percent of the fade from its left end, from 1 to 99.
        x_point: f64,
    }
}

/// Which end of a clip's sound fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FadeEnd {
    /// The fade in at the start.
    In,
    /// The fade out at the end.
    Out,
}

/// The Fade In or Fade Out of Batch Fades.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchFade {
    /// The length in frames, 1 or more.
    pub frames: i64,
    /// The curve: X-Level and X-Point as in `clip.set`. Left out, a
    /// straight line.
    #[serde(default)]
    pub x_level: Option<f64>,
    #[serde(default)]
    pub x_point: Option<f64>,
    /// Replace a fade that a clip has. Without it, that fade stays.
    #[serde(default)]
    pub overwrite: bool,
}

/// The Crossfade of Batch Fades.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchCrossFade {
    /// The length in frames, 1 or more, centered on the edit.
    pub frames: i64,
    /// `equal_power` keeps the power of the sound (a Cross Fade +3 dB).
    /// `equal_gain` keeps its gain (a Cross Fade 0 dB).
    #[serde(default)]
    pub kind: CrossFadeKind,
    /// Replace a transition that an edit has. Without it, that transition
    /// stays.
    #[serde(default)]
    pub overwrite: bool,
}

/// How a cross fade of Batch Fades keeps the level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossFadeKind {
    #[default]
    EqualPower,
    EqualGain,
}

crate::patch_struct! {
    #[serde(deny_unknown_fields)]
    pub struct EqualizerSet {
        /// The switch. Off keeps the bands, and the sound plays without them.
        /// On brings them back. The first time on, bands 2 to 5 are on and
        /// bands 1 and 6 are off.
        on: bool,
        ;
        /// The bands to change.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bands: Vec<EqBandSet>,
    }
}

/// A change to one band of an equalizer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EqBandSet {
    /// The band, from 1 to 6.
    pub band: u32,
    /// On or off. Off keeps its values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Its filter. On a clip, band 1 has `lo_shelf`, `bell`, `notch`,
    /// `hi_shelf` and `hi_pass`, and band 6 has `lo_pass`, `lo_shelf`,
    /// `bell`, `notch` and `hi_shelf`. On a track, band 1 has `lo_shelf`,
    /// `bell`, `hi_shelf` and `hi_pass`, and band 6 has `lo_pass`,
    /// `lo_shelf`, `bell` and `hi_shelf`. Bands 2 to 5 have `lo_shelf`,
    /// `bell`, `notch` and `hi_shelf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::model::EqKind>,
    /// Its frequency in Hz, from 20 to 22000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq: Option<f64>,
    /// Its gain in dB: on a clip from -70 to 24, on a track from -20 to
    /// 20. Only `bell`, `lo_shelf` and `hi_shelf` use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f64>,
    /// Its width: on a clip from 0.3 to 100, on a track from 0.3 to 10.3.
    /// A track keeps the Q of its step of 1/15: 0.55 becomes 8/15.
    /// `bell` uses it, and on a track of the `fire` type the shelves too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<f64>,
}

crate::patch_struct! {
    /// A change to a track's equalizer: each field given replaces its own, and
    /// the rest stay as they are. A new one is flat, of the `fire` type, and
    /// on unless `on` is false. Band 1 is a `hi_pass` at 70 Hz and band 6 a
    /// `lo_pass` at 22000 Hz, both off, with slopes of 12 dB per octave. Band 2
    /// is a `lo_shelf` at 118 Hz, bands 3 and 4 are `bell` filters at 240 and
    /// 1223 Hz with Q 16/15, and band 5 is a `hi_shelf` at 6048 Hz. The shelves
    /// have Q 7/3.
    #[serde(deny_unknown_fields)]
    pub struct TrackEqualizerSet {
        /// A named preset, applied before the other fields given. It sets the
        /// type `earth`, the switch on, the Gain and every band.
        preset: crate::model::EqPreset,
        /// The switch. Off keeps the bands, and the sound plays without them.
        /// On brings them back.
        on: bool,
        /// The response curve of all the bands: `earth`, `air`, `ice` or
        /// `fire`.
        r#type: crate::model::EqType,
        /// The slope of band 1 as a `hi_pass` filter, in dB per octave: 6,
        /// 12, 18 or 24.
        hi_pass_slope: u32,
        /// The slope of band 6 as a `lo_pass` filter, in dB per octave: 6,
        /// 12, 18 or 24.
        lo_pass_slope: u32,
        /// The Gain after the bands, in dB, from -20 to 20. A value past an
        /// end goes to that end.
        gain_db: f64,
        ;
        /// The bands to change.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bands: Vec<EqBandSet>,
    }
}
