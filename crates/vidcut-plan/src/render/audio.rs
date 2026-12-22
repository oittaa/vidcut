use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;
use vidcut_project::model::SheetId;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_project::duck::Dip;
use vidcut_project::fades::Curve;
use vidcut_project::model::{
    BusOrTrack, BusSend, Clip, ClipAudio, ClipId, Clips, CompoundTarget, DuckDetect, Keyframe,
    Media, MediaFile, OpenCompound, Project, Timed, TrackFormat, TrackId, TrackKind, TrackView,
    VcaId,
};
use vidcut_project::model::{MediaId, TimelineId};
use vidcut_project::time::Rational;
use vidcut_project::transitions;

use super::plan::LaneTrack;
use super::sounds::MixParts;
use super::video::{clip_file, origin_of, zero_i64};

/// The mix of a track: its lanes. The mix goes through the track's Dialogue
/// Leveler, its inserts, its Dynamics, its equalizer, its pan and its fader,
/// in that order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Strip {
    /// The track that this strip belongs to. Left out for sidechains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    /// The lanes of the plan's `audio` that it mixes: its track's own.
    pub lanes: Vec<usize>,
    /// The Dialogue Leveler of its track. It runs on the whole mix, across
    /// the edges and gaps of the clips. Left out when it is not heard, and
    /// on a track of more than two channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leveler: Option<vidcut_project::model::DialogueLeveler>,
    /// The effects on the inserts of its track that are heard, in their
    /// order. They run on the whole mix, across the edges and gaps of the
    /// clips. Left out when there are none, and while Effects In is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<vidcut_project::model::Insert>,
    #[serde(skip)]
    pub insert_slots: Vec<usize>,
    /// The Dynamics of its track. Left out when they are not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<vidcut_project::model::TrackDynamics>,
    /// The sound that its Compressor reads, the Sidechain: that of the source
    /// track, after the volume of its clips. The strip has none of the mute,
    /// fader or pan of the track, and its Dynamics read their own sound. Left
    /// out without a Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SoundMix>,
    /// The equalizer of its track. Left out when it is not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<vidcut_project::model::TrackEqualizer>,
    /// The order of the inserts, the Dynamics and the equalizer of its track.
    /// Left out for `fx_dy_eq`, the usual order.
    #[serde(
        default,
        skip_serializing_if = "vidcut_project::model::EffectsOrder::is_default"
    )]
    pub effects_order: vidcut_project::model::EffectsOrder,
    /// The input trim of its track, in dB, before the inserts, the Dynamics
    /// and the equalizer. Left out at 0.
    #[serde(default, skip_serializing_if = "is_centered")]
    pub trim_db: f64,
    /// Flips the polarity of its track before the inserts, the Dynamics and
    /// the equalizer. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// The pan of its track as heard, from -100 to 100: 0 when its switch
    /// is off. The pan of each clip of its lanes adds to it. Left out at 0.
    #[serde(default, skip_serializing_if = "is_centered")]
    pub pan: f64,
    /// The pan law of its track: `mono` on a mono track. Left out for
    /// `stereo`, the law of every other track.
    #[serde(default, skip_serializing_if = "PanLaw::is_stereo")]
    pub law: PanLaw,
    /// The fader of its track, in dB. At the bottom of the fader, its
    /// outputs and its sends without `pre` get no sound.
    pub gain_db: f64,
    /// The channels that it mixes in: those of the widest bus that its
    /// track goes to. Left out in a mix with no buses, which mixes in the
    /// plan's channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<TrackFormat>,
    /// The buses that it goes to, as indexes of the plan's `buses`: those
    /// of its track. Left out in a mix with no buses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<usize>,
    /// The Bus Sends of its track that are heard. Left out when there are
    /// none, and in a mix with no buses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<StripSend>,
    /// Its track is muted, or a solo of another track silences it. Only its
    /// sends with `pre` get its sound. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// The fader of its track over time, in dB, from its automation. The
    /// fader of its VCA, in `gain_db`, adds to it. Left out when its track
    /// has no fader points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fader: Option<vidcut_project::automation::Curve>,
    /// The pan of its track over time, from its automation, in place of
    /// `pan`. Left out when its track has no pan points, and when its pan
    /// is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_curve: Option<vidcut_project::automation::Curve>,
    /// Where the automation of its track mutes it: at 1. Only its sends
    /// with `pre` get its sound there. Left out when its track has no mute
    /// points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<vidcut_project::automation::Curve>,
    /// The automated fader curves of the VCAs above this strip, summed in dB
    /// with `gain_db` and `fader`. Left out when none of its VCAs has fader
    /// points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_faders: Vec<vidcut_project::automation::Curve>,
    /// The automated mute curves of the VCAs above this strip: 1 mutes the
    /// strip. Left out when none of its VCAs has mute points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_mutes: Vec<vidcut_project::automation::Curve>,
    /// Automatic Delay Compensation for this strip's inserts. Usual: on.
    #[serde(default = "strip_adc_on", skip_serializing_if = "is_strip_adc_on")]
    pub adc: bool,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            track: None,
            lanes: Vec::new(),
            leveler: None,
            inserts: Vec::new(),
            insert_slots: Vec::new(),
            dynamics: None,
            key: None,
            equalizer: None,
            effects_order: Default::default(),
            trim_db: 0.0,
            polarity: false,
            pan: 0.0,
            law: PanLaw::Stereo,
            gain_db: 0.0,
            format: None,
            outputs: Vec::new(),
            sends: Vec::new(),
            muted: false,
            fader: None,
            pan_curve: None,
            mute: None,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            adc: true,
        }
    }
}

fn strip_adc_on() -> bool {
    true
}

fn is_strip_adc_on(on: &bool) -> bool {
    *on
}

/// A Bus Send of a strip: its sound to one more bus, at the level of the
/// send.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StripSend {
    /// The bus, as an index of the plan's `buses`.
    pub bus: usize,
    /// The level of the send, in dB.
    pub gain_db: f64,
    /// The pan of a send of a Mono track, from -100 to 100, by the mono pan
    /// law. The pans of the strip and of its clips do not act on it. Left
    /// out on a strip of more than one channel: the send then takes the pan
    /// of the strip and of its clips, as the outputs do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// It takes the sound before the fader and the mute of the strip. Left
    /// out when false: it takes the sound after them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre: bool,
}

/// A bus of the timeline: it mixes the strips and the buses that go to
/// it. Its inserts and Dynamics run on the mix before its fader.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BusMix {
    /// Its id: a bus (`B2`) or a monitored audio track.
    pub id: BusOrTrack,
    /// Its channels.
    pub format: TrackFormat,
    /// Its fader, in dB.
    pub gain_db: f64,
    /// It is muted, or its fader is at the bottom. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
    /// The buses that it goes to, as indexes of the plan's `buses`. Left
    /// out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<usize>,
    /// The Bus Sends of this bus that are heard. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<StripSend>,
    /// Its pan into its `outputs` and `sends` of two channels or more, from
    /// -100 to 100, by the pan law of a track of its `format`. Left out at 0.
    #[serde(default, skip_serializing_if = "is_centered")]
    pub pan: f64,
    /// The automated fader curves of the VCAs above this bus, summed in dB
    /// with `gain_db`. Left out when none of its VCAs has fader points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_faders: Vec<vidcut_project::automation::Curve>,
    /// The automated mute curves of the VCAs above this bus: 1 mutes the
    /// bus. Left out when none of its VCAs has mute points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_mutes: Vec<vidcut_project::automation::Curve>,
    /// The effects on its inserts that are heard, in their order. Left out
    /// when there are none, and while Effects In is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<vidcut_project::model::Insert>,
    #[serde(skip)]
    pub insert_slots: Vec<usize>,
    /// The order of its inserts and its Dynamics. Left out for `fx_dy_eq`,
    /// the usual order.
    #[serde(
        default,
        skip_serializing_if = "vidcut_project::model::EffectsOrder::is_default"
    )]
    pub effects_order: vidcut_project::model::EffectsOrder,
    /// Its Dynamics. Left out when they are not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<vidcut_project::model::TrackDynamics>,
    /// The sound of a track that its Compressor reads, the Sidechain. Left
    /// out without a track Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SoundMix>,
    /// The bus that its Compressor reads, as an index of the plan's `buses`.
    /// Left out without a bus Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_bus: Option<usize>,
}

impl Default for BusMix {
    fn default() -> Self {
        Self {
            id: BusOrTrack::Bus(vidcut_project::model::FIRST_BUS),
            format: TrackFormat::default(),
            gain_db: 0.0,
            silent: false,
            outputs: Vec::new(),
            sends: Vec::new(),
            pan: 0.0,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            inserts: Vec::new(),
            insert_slots: Vec::new(),
            effects_order: vidcut_project::model::EffectsOrder::default(),
            dynamics: None,
            key: None,
            key_bus: None,
        }
    }
}

pub(super) fn is_first(bus: &usize) -> bool {
    *bus == 0
}

pub(super) fn no_lead(lead: &i64) -> bool {
    *lead == 0
}

/// A mix of its own inside the plan: the sound of a compound clip or of a
/// nested timeline, or the sound that a Sidechain or a ducking reads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoundMix {
    /// The lanes of its tracks.
    pub audio: Vec<Vec<AudioPiece>>,
    /// The mix of each of its tracks.
    pub strips: Vec<Strip>,
    /// Its buses. Its sound is that of the first. Left out for a Sidechain
    /// and a ducking, which read the strips.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<BusMix>,
    /// The ducking of its lanes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ducking: Vec<Ducking>,
    /// The samples before the first that the plan needs: its inserts and
    /// effects hear them, and a ducking finds a source there. Left out at 0.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub lead: i64,
}

impl SoundMix {
    pub fn of_lanes(audio: Vec<Vec<AudioPiece>>) -> Self {
        Self {
            strips: vec![Strip {
                lanes: (0..audio.len()).collect(),
                ..Strip::default()
            }],
            audio,
            buses: Vec::new(),
            ducking: Vec::new(),
            lead: 0,
        }
    }

    pub fn parts(&self) -> MixParts<'_> {
        MixParts {
            audio: &self.audio,
            strips: &self.strips,
            buses: &self.buses,
            ducking: &self.ducking,
        }
    }
}

/// A ducked track's lanes, and the sounds that dip them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ducking {
    /// The lanes of the plan's `audio` that it dips: its track's.
    pub lanes: Vec<usize>,
    pub dip: Dip,
    pub detect: DuckDetect,
    /// The peak in dBFS from which a source is active, by level.
    pub threshold_db: f64,
    /// The sound of its source tracks, where it can reach the plan.
    pub sources: SoundMix,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Heard {
    /// The channels of the stream that its track plays, from 0, in the
    /// order of the track's channels. On a Mono or Stereo track, one
    /// channel plays on each side.
    pub channels: Vec<u32>,
    /// The channels of its track. Left out when stereo.
    #[serde(default, skip_serializing_if = "TrackFormat::is_stereo")]
    pub format: TrackFormat,
    /// Target track channel slots for each entry in `channels`, when remapped
    /// across streams. Left out when slots are `0..channels.len()`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<u32>,
}

impl Heard {
    pub fn every(channels: u16) -> Self {
        let most = u16::from(vidcut_project::model::ADAPTIVE_MOST);
        Self {
            channels: (0..u32::from(channels)).collect(),
            format: TrackFormat::Adaptive(channels.clamp(1, most) as u8),
            slots: Vec::new(),
        }
    }
}

/// Where the sound of a piece comes from.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SoundSource {
    File(Box<SoundFile>),
    /// The sound inside a compound clip or a nested timeline. Its first
    /// sample is the source position 0 of the piece.
    Mix(Arc<SoundMix>),
}

impl PartialEq for SoundSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Mix(a), Self::Mix(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

/// An audio stream of a media file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoundFile {
    pub media: MediaId,
    #[serde(flatten)]
    pub path: MediaFile,
    /// Which of the media's audio streams.
    pub stream: u32,
    /// The channels of the stream that its track plays. Left out, all of
    /// them play as the stream's own layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<Heard>,
    /// Raw timestamp (s) that source position 0 refers to (`o`).
    pub origin: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AudioPiece {
    Source {
        from: SoundSource,
        /// First source sample, counted at the plan's sample rate from source
        /// position 0.
        source_sample: i64,
        samples: i64,
        gain_db: f64,
        /// Its track's fader is at the bottom: no sound, until a fader
        /// preview moves the lane's gain.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        silent: bool,
        /// Source samples per sample heard (decision D48), the pitch kept;
        /// below 0 the source plays backward from `source_sample`.
        #[serde(default = "normal_speed", skip_serializing_if = "is_normal_speed")]
        speed: f64,
        /// It goes on from the piece before, in the next section of its
        /// clip's speed: the sound plays on through the change.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        joined: bool,
        /// Its clip's Elastic Wave: how the sound keeps its pitch at
        /// `speed`. Left out when off.
        #[serde(
            default,
            skip_serializing_if = "vidcut_project::model::ElasticWave::is_off"
        )]
        elastic_wave: vidcut_project::model::ElasticWave,
        /// The first piece of its clip: its clip's Reverb starts here, with
        /// nothing from the clip before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        opens: bool,
        /// A cross fade over it (decision D50): its gain on top of
        /// `gain_db`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade: Option<Box<Fade>>,
        /// Its clip's fades: their gains on top of `gain_db`.
        #[serde(default, skip_serializing_if = "<[Fade]>::is_empty")]
        edges: Box<[Fade]>,
        /// Its clip's volume keyframes (decision D81): their gain at each
        /// sample heard, on top of `gain_db`, which then holds the
        /// track's fader only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyed: Option<Box<Keyed>>,
        /// Voice Isolation's Amount over it, up to 100: the clip's own,
        /// else its track's; left out when that is off or at 0, where the
        /// model does not run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        isolation: Option<f64>,
        /// Its clip's pan, from -100 to 100. Left out at 0.
        #[serde(default, skip_serializing_if = "is_centered")]
        pan: f64,
        /// Its clip's pan keyframes: their pan at each sample heard, in place
        /// of `pan`. Left out when unkeyed or when pan is off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan_keyed: Option<Box<Keyed>>,
        /// Its clip's equalizer, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        equalizer: Option<Box<vidcut_project::model::Equalizer>>,
        /// Its clip's Dialogue Leveler, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leveler: Option<Box<vidcut_project::model::DialogueLeveler>>,
        /// Its clip's compressor, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compressor: Option<Box<vidcut_project::model::ClipCompressor>>,
        /// Its clip's Noise Reduction, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noise_reduction: Option<Box<vidcut_project::model::NoiseReduction>>,
        /// Its clip's Reverb, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverb: Option<Box<vidcut_project::model::Reverb>>,
        /// Its clip's audio plugins that are on, in order.
        #[serde(
            default,
            skip_serializing_if = "<[vidcut_project::model::AudioPlugin]>::is_empty"
        )]
        plugins: Box<[vidcut_project::model::AudioPlugin]>,
        #[serde(skip)]
        clip: Option<vidcut_project::model::ClipId>,
        #[serde(skip)]
        plugin_slots: Box<[usize]>,
    },
    Silence {
        samples: i64,
    },
}

/// A clip's audio keyframes over a piece of its sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyed {
    /// The keyframes, their frames on `at`'s axis in project frames.
    pub keys: Vec<Keyframe>,
    /// Plan samples in a project frame.
    pub per_frame: f64,
    /// The piece's first sample on the keyframes' axis, in plan samples:
    /// the source sample, or on a clip with a speed, the sample on the
    /// retimed source.
    pub at: f64,
}

impl Keyed {
    pub(crate) fn db_at(&self, sample: f64) -> f64 {
        vidcut_project::keyframes::value_at(&self.keys, sample / self.per_frame).map_or(0.0, |v| {
            v.clamp(
                *vidcut_project::fader::GAIN.start(),
                *vidcut_project::fader::GAIN.end(),
            )
        })
    }

    pub fn gain(&self, sample: f64) -> f32 {
        10f64.powf(self.db_at(sample) / 20.0) as f32
    }

    pub fn pan_at(&self, sample: f64) -> f64 {
        vidcut_project::keyframes::value_at(&self.keys, sample / self.per_frame).map_or(0.0, |v| {
            v.clamp(
                *vidcut_project::fader::PAN.start(),
                *vidcut_project::fader::PAN.end(),
            )
        })
    }
}

/// A sound's gain through a cross fade (decision D50) or a clip's fade:
/// rising from silence to all of it along its curve, or falling when
/// `falling`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fade {
    /// Samples of the fade before the piece's first.
    pub at: i64,
    /// The fade's length in samples.
    pub of: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub falling: bool,
    pub curve: Curve,
}

fn clip_fades(c: Timed<&Clip>, fps: Rational, rate: u32) -> Vec<(i64, i64, bool, Curve)> {
    let Some(a) = c.audio.as_ref() else {
        return Vec::new();
    };
    let (into, out) = a.fade_lengths(c.duration);
    let per_frame = f64::from(rate) / fps.as_f64();
    let samples = |frames: f64| (frames * per_frame).round() as i64;
    let (first, last) = (
        fps.frame_to_sample(c.start, rate),
        fps.frame_to_sample(c.end(), rate),
    );
    let mut fades = Vec::new();
    if let Some(f) = a.fade_in.filter(|_| into > 0.0) {
        fades.push((first, samples(into), false, Curve::Power(f.power(false))));
    }
    if let Some(f) = a.fade_out.filter(|_| out > 0.0) {
        let of = samples(out);
        fades.push((last - of, of, true, Curve::Power(f.power(true))));
    }
    fades.retain(|f| f.1 > 0);
    fades
}

impl Fade {
    pub fn gain(&self, s: i64) -> f64 {
        let x = ((self.at + s) as f64 / self.of as f64).clamp(0.0, 1.0);
        self.curve.gain(if self.falling { 1.0 - x } else { x })
    }

    pub fn starts_silent(&self) -> bool {
        self.falling == matches!(self.curve, Curve::Under(..)) && self.at == 0
    }

    pub fn ends_silent(&self, samples: i64) -> bool {
        self.falling != matches!(self.curve, Curve::Under(..)) && self.at + samples >= self.of
    }
}

pub fn edges_gain(edges: &[Fade], s: i64) -> f64 {
    let mut g = 1.0;
    let mut over: Option<(u32, f64)> = None;
    for f in edges {
        let Curve::Under(_, h) = f.curve else {
            g *= f.gain(s);
            continue;
        };
        let top = 1.0 - f.gain(s);
        over = match over {
            Some((o, t)) if o == h => Some((o, t * top)),
            Some((_, t)) => {
                g *= 1.0 - t;
                Some((h, top))
            }
            None => Some((h, top)),
        };
    }
    g * over.map_or(1.0, |(_, t)| 1.0 - t)
}

fn normal_speed() -> f64 {
    1.0
}

fn is_normal_speed(speed: &f64) -> bool {
    *speed == 1.0
}

fn is_centered(pan: &f64) -> bool {
    *pan == 0.0
}

/// How a pan sets the gain of each side of the mix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanLaw {
    /// The law of a stereo track: the near side has the gain 1 + S and the
    /// far side 1 - S, down to -6 dB, with S the size of the pan over 100.
    #[default]
    Stereo,
    /// The law of a mono track: -3 dB on each side at 0, and the near side
    /// at 0 dB with the far side silent at 100.
    Mono,
}

const MONO_PAN: [(f64, f64, f64); 42] = [
    (0.0, -3.0, -3.0),
    (0.5, -3.0, -3.0),
    (1.0, -2.9, -3.1),
    (2.0, -2.8, -3.2),
    (2.5, -2.7, -3.2),
    (3.0, -2.7, -3.3),
    (4.0, -2.6, -3.4),
    (5.0, -2.5, -3.5),
    (6.0, -2.4, -3.6),
    (10.0, -2.1, -4.0),
    (15.0, -1.8, -4.6),
    (20.0, -1.5, -5.3),
    (25.0, -1.2, -6.1),
    (30.0, -1.0, -7.0),
    (35.0, -0.8, -8.0),
    (37.25, -0.7, -8.5),
    (37.5, -0.7, -8.5),
    (37.75, -0.7, -8.6),
    (40.0, -0.6, -9.1),
    (45.0, -0.5, -10.4),
    (50.0, -0.4, -11.8),
    (51.0, -0.4, -12.1),
    (52.0, -0.3, -12.4),
    (53.0, -0.3, -12.7),
    (54.0, -0.3, -13.1),
    (55.0, -0.3, -13.4),
    (60.0, -0.2, -15.2),
    (62.5, -0.2, -16.3),
    (65.0, -0.1, -17.4),
    (70.0, -0.1, -19.9),
    (75.0, -0.1, -22.9),
    (80.0, 0.0, -26.7),
    (85.0, 0.0, -31.6),
    (90.0, 0.0, -38.6),
    (94.0, 0.0, -47.5),
    (95.0, 0.0, -50.6),
    (96.0, 0.0, -54.5),
    (97.0, 0.0, -59.5),
    (97.5, 0.0, -62.7),
    (98.0, 0.0, -66.5),
    (99.0, 0.0, -78.6),
    (100.0, 0.0, f64::NEG_INFINITY),
];

impl PanLaw {
    pub fn of(format: TrackFormat) -> Self {
        match format {
            TrackFormat::Mono => Self::Mono,
            _ => Self::Stereo,
        }
    }

    fn is_stereo(&self) -> bool {
        *self == Self::Stereo
    }

    pub(super) fn sides(self, share: f64) -> (f64, f64) {
        match self {
            Self::Stereo => {
                let steps = |gain: f64| (gain.log10() * 200.0).round() / 10.0;
                (steps(1.0 + share), steps(1.0 - share).max(-6.0))
            }
            Self::Mono => {
                let steps = |db: f64| (db * 10.0).round() / 10.0;
                let at = 100.0 * share;
                let i = MONO_PAN
                    .partition_point(|row| row.0 < at)
                    .clamp(1, MONO_PAN.len() - 1);
                let ((p0, near0, far0), (p1, near1, far1)) = (MONO_PAN[i - 1], MONO_PAN[i]);
                let u = (at - p0) / (p1 - p0);
                let root = |db: f64| 10f64.powf(db / 40.0);
                let between =
                    |a: f64, b: f64| steps(40.0 * (root(a) + (root(b) - root(a)) * u).log10());
                (between(near0, near1), between(far0, far1))
            }
        }
    }

    pub fn db(self, pan: f64) -> (f64, f64) {
        let (near, far) = self.sides((pan.abs() / 100.0).min(1.0));
        if pan < 0.0 { (near, far) } else { (far, near) }
    }

    pub(super) fn track_db(self, pan: f64) -> (f64, f64) {
        let (left, right) = self.db(pan);
        let heard = |db: f64| if db == f64::NEG_INFINITY { 0.0 } else { db };
        (heard(left), heard(right))
    }

    pub fn track_gains(self, pan: f64) -> (f32, f32) {
        let (left, right) = self.track_db(pan);
        (
            10f64.powf(left / 20.0) as f32,
            10f64.powf(right / 20.0) as f32,
        )
    }

    pub fn clip_gains(self, clip: f64, track: f64) -> (f32, f32) {
        let (left, right) = self.db(clip + track);
        let (track_left, track_right) = self.track_db(track);
        (
            10f64.powf((left - track_left) / 20.0) as f32,
            10f64.powf((right - track_right) / 20.0) as f32,
        )
    }
}

impl AudioPiece {
    pub fn samples(&self) -> i64 {
        match self {
            Self::Source { samples, .. } | Self::Silence { samples } => *samples,
        }
    }

    pub fn file(&self) -> Option<&SoundFile> {
        match self {
            Self::Source {
                from: SoundSource::File(f),
                ..
            } => Some(f),
            _ => None,
        }
    }

    pub fn mix(&self) -> Option<&Arc<SoundMix>> {
        match self {
            Self::Source {
                from: SoundSource::Mix(m),
                ..
            } => Some(m),
            _ => None,
        }
    }

    pub(crate) fn mix_mut(&mut self) -> Option<&mut Arc<SoundMix>> {
        match self {
            Self::Source {
                from: SoundSource::Mix(m),
                ..
            } => Some(m),
            _ => None,
        }
    }
}

fn project_inside(p: &Project, t: TrackView<'_>, c: &Clip) -> Result<Option<Project>> {
    let Some(k) = p.clip_played(c) else {
        return Ok(None);
    };
    let mut inner = p.clone();
    if !vidcut_project::nesting::is_nested(p, k.id()) {
        let mut tracks = vidcut_project::nesting::played_tracks(k, c, TrackKind::Audio);
        for ti in (0..tracks.len()).filter(|_| k.multicam()) {
            tracks.head_mut(ti).format = t.format;
            if !c.sound_channels.is_empty() {
                tracks
                    .track_mut(ti)
                    .clips()
                    .each(|_| true, |x| x.sound_channels.clone_from(&c.sound_channels));
            }
        }
        inner.compound_path = vec![OpenCompound {
            compound: k.id(),
            target: CompoundTarget::Pooled { compound: k.id() },
        }];
        *inner.tracks_mut(&inner.open_sheet()) = tracks;
        return Ok(Some(inner));
    }
    if p.place_timeline() == Some(k.id()) {
        return Ok(None);
    }
    inner.compound_path.clear();
    let timelines: HashSet<TimelineId> = inner.timelines.iter().map(|t| t.id).collect();
    inner.compounds.retain(|k| !timelines.contains(&k.id));
    inner.open_timeline(k.id())?;
    if let Some(t) = inner.timeline_mut() {
        t.monitor = None;
    }
    Ok(Some(inner))
}

fn mix_inside(
    p: &Project,
    t: TrackView<'_>,
    c: Timed<&Clip>,
    (from, to): (i64, i64),
) -> Result<Option<(SoundSource, i64, i64)>> {
    let s = p.flat_settings();
    let reach = (c.runs(from, to).into_iter())
        .filter_map(|(x, y)| {
            let speed = c.pace().rate(x - c.start);
            let first = source_sample(p, c, x);
            let last = source_sample(p, c, y);
            (speed != 0.0).then_some((first.min(last), first.max(last)))
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let Some((first, last)) = reach.filter(|r| r.1 > 0) else {
        return Ok(None);
    };
    let Some(inner) = project_inside(p, t, &c)? else {
        return Ok(None);
    };
    let fps = inner.fps();
    let frame = |sample: i64| sample as f64 * fps.as_f64() / f64::from(s.sample_rate);
    let a = (frame(first).floor() as i64).max(0);
    let b = (frame(last).ceil() as i64).max(a + 1);
    let (mut mix, lead) = super::plan::sound_mix(&inner, &inner.open_sheet(), a, b)?;
    if mix.audio.is_empty() {
        return Ok(None);
    }
    if !inner.compound_path.is_empty() {
        for bus in &mut mix.buses {
            bus.format = t.format;
        }
    }
    let zero = fps.frame_to_sample(a - lead, s.sample_rate);
    let mix_samples = mix
        .audio
        .iter()
        .map(|l| l.iter().map(AudioPiece::samples).sum::<i64>())
        .max()
        .unwrap_or(0);
    Ok(Some((SoundSource::Mix(Arc::new(mix)), zero, mix_samples)))
}

fn push_clipped(lane: &mut Vec<AudioPiece>, mut piece: AudioPiece, file_samples: i64) {
    let mut tail = 0i64;
    if let AudioPiece::Source {
        source_sample,
        samples,
        speed,
        keyed,
        pan_keyed,
        fade,
        edges,
        ..
    } = &mut piece
    {
        let lead = if *speed > 0.0 && *source_sample < 0 {
            (((-*source_sample) as f64 / *speed).ceil() as i64).clamp(0, *samples)
        } else if *speed < 0.0 && file_samples > 0 && *source_sample > file_samples {
            (((*source_sample - file_samples) as f64 / (-*speed)).ceil() as i64).clamp(0, *samples)
        } else {
            0
        };
        if lead > 0 {
            push_audio(lane, AudioPiece::Silence { samples: lead });
            *source_sample += (lead as f64 * *speed).round() as i64;
            if *speed > 0.0 {
                *source_sample = (*source_sample).max(0);
            } else {
                *source_sample = (*source_sample).min(file_samples);
            }
            *samples -= lead;
            if let Some(k) = keyed.as_mut() {
                k.at += lead as f64;
            }
            if let Some(k) = pan_keyed.as_mut() {
                k.at += lead as f64;
            }
            if let Some(f) = fade.as_mut() {
                f.at += lead;
            }
            for e in edges.iter_mut() {
                e.at += lead;
            }
        }
        if *samples > 0 {
            if *speed > 0.0 && file_samples > 0 {
                let end_sample = *source_sample + (*samples as f64 * *speed).round() as i64;
                if end_sample > file_samples {
                    let keep =
                        (((file_samples - *source_sample).max(0) as f64) / *speed).floor() as i64;
                    let keep = keep.clamp(0, *samples);
                    tail = *samples - keep;
                    *samples = keep;
                }
            } else if *speed < 0.0 {
                let end_sample = *source_sample + (*samples as f64 * *speed).round() as i64;
                if end_sample < 0 {
                    let keep = (((*source_sample).max(0) as f64) / (-*speed)).floor() as i64;
                    let keep = keep.clamp(0, *samples);
                    tail = *samples - keep;
                    *samples = keep;
                }
            }
        }
    }
    push_audio(lane, piece);
    if tail > 0 {
        push_audio(lane, AudioPiece::Silence { samples: tail });
    }
}

pub(super) fn push_audio(out: &mut Vec<AudioPiece>, piece: AudioPiece) {
    if piece.samples() <= 0 {
        return;
    }
    match (out.last_mut(), &piece) {
        (Some(AudioPiece::Silence { samples }), AudioPiece::Silence { samples: more }) => {
            *samples += more
        }
        (
            Some(AudioPiece::Source {
                from,
                source_sample,
                samples,
                gain_db,
                speed,
                fade,
                edges,
                isolation,
                keyed,
                pan,
                pan_keyed,
                equalizer,
                leveler,
                compressor,
                noise_reduction,
                reverb,
                plugins,
                clip,
                plugin_slots,
                ..
            }),
            AudioPiece::Source {
                from: from2,
                source_sample: s2,
                samples: n2,
                gain_db: g2,
                speed: sp2,
                fade: f2,
                edges: x2,
                isolation: i2,
                keyed: k2,
                pan: p2,
                pan_keyed: pk2,
                equalizer: e2,
                leveler: l2,
                compressor: c2,
                noise_reduction: nr2,
                reverb: rv2,
                plugins: pl2,
                clip: cl2,
                plugin_slots: ps2,
                opens: o2,
                ..
            },
        ) if gain_db == g2
            && isolation == i2
            && pan == p2
            && equalizer == e2
            && leveler == l2
            && compressor == c2
            && noise_reduction == nr2
            && reverb == rv2
            && plugins == pl2
            && (plugins.is_empty() || (clip == cl2 && plugin_slots == ps2))
            && !(*o2 && (rv2.is_some() || !pl2.is_empty()))
            && keyed
                .as_ref()
                .map(|k| (&k.keys, k.per_frame, k.at + *samples as f64))
                == k2.as_ref().map(|k| (&k.keys, k.per_frame, k.at))
            && pan_keyed
                .as_ref()
                .map(|k| (&k.keys, k.per_frame, k.at + *samples as f64))
                == pk2.as_ref().map(|k| (&k.keys, k.per_frame, k.at))
            && *speed == 1.0
            && *sp2 == 1.0
            && fade.is_none()
            && f2.is_none()
            && edges.is_empty()
            && x2.is_empty()
            && *source_sample + *samples == *s2
            && from == from2 =>
        {
            *samples += n2
        }
        _ => out.push(piece),
    }
}

fn under_fades(
    over: Option<Clips<'_>>,
    c: Timed<&Clip>,
    fps: Rational,
    rate: u32,
) -> Vec<(i64, i64, bool, Curve)> {
    let (x, y) = (
        fps.frame_to_sample(c.start, rate),
        fps.frame_to_sample(c.end(), rate),
    );
    (over.into_iter().flatten().enumerate())
        .filter(|(_, h)| h.start < c.end() && c.start < h.end())
        .flat_map(|(i, h)| (clip_fades(h, fps, rate).into_iter()).map(move |f| (i, f)))
        .filter(|&(_, (from, of, ..))| from < y && x < from + of)
        .filter_map(|(i, (from, of, falling, curve))| match curve {
            Curve::Power(k) => Some((from, of, falling, Curve::Under(k, i as u32))),
            _ => None,
        })
        .collect()
}

fn track_lanes(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    silent: bool,
    span: (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let track = p.tracks(sheet_id).at(ti);
    let mut out = Vec::new();
    for layer in 0..=track.layers.len() {
        let passes = (track.row(layer).into_iter().flatten())
            .filter_map(|c| Some(mapped_streams(p, &c)?.len()))
            .fold(1, usize::max);
        for pass in 0..passes {
            out.extend(row_lanes(p, sheet_id, (ti, layer), pass, silent, span)?);
        }
    }
    Ok(out)
}

fn mapped_streams(p: &Project, c: &Clip) -> Option<Vec<vidcut_project::model::Stream>> {
    if c.sound_channels.is_empty() {
        return None;
    }
    let m = p.clip_media(c)?;
    Some(vidcut_project::model::streams_of(
        &m.info,
        &c.sound_channels,
    ))
}

fn pass_of<'a>(p: &Project, c: Timed<&'a Clip>, pass: usize) -> Option<Timed<Cow<'a, Clip>>> {
    let Some(streams) = mapped_streams(p, &c) else {
        return (pass == 0).then_some(Timed {
            start: c.start,
            clip: Cow::Borrowed(c.clip),
        });
    };
    let several = streams.len() > 1;
    let (stream, channels, slots) = streams.into_iter().nth(pass)?;
    let mut c = c.cloned();
    if let Some(a) = c.audio.as_mut() {
        (a.stream, a.channels) = (stream, channels);
    }
    let moved = (slots.iter().enumerate()).any(|(i, &s)| s != i as u32);
    c.sound_channels = match several || moved {
        true => slots,
        false => Vec::new(),
    };
    Some(Timed {
        start: c.start,
        clip: Cow::Owned(c.clip),
    })
}

struct ClipSound<'a> {
    clip: Timed<Cow<'a, Clip>>,
    from: SoundSource,
    zero: i64,
    file_samples: i64,
    keys_from: i64,
    end: i64,
}

fn clip_sound<'a>(
    p: &Project,
    t: TrackView<'_>,
    c: Timed<&'a Clip>,
    (from, to): (i64, i64),
) -> Result<Option<ClipSound<'a>>> {
    let Some(audio) = c.audio.as_ref() else {
        return Ok(None);
    };
    let clip = c.heard();
    let file = match c.compound().is_some() {
        true => None,
        false => Some(clip_file(p, &c)?),
    };
    let end = match (&clip.clip, file) {
        (Cow::Borrowed(_), _) => i64::MAX,
        (Cow::Owned(h), Some(m)) => clip.start + p.media_limit(m) - h.source_in,
        (Cow::Owned(h), None) => {
            let frames = p.clip_played(&c).map_or(0, |k| p.compound_frames(k));
            clip.start + frames - h.source_in
        }
    };
    let source = match file {
        Some(m) => {
            let (r, lim) = p.media_limit_at(m, p.fps());
            let samples = (lim / r.as_f64() * f64::from(p.settings.sample_rate)).round() as i64;
            Some((file_of(m, &clip, audio, t.format), 0, samples))
        }
        None => mix_inside(p, t, clip.view(), (from, to.min(end)))?,
    };
    Ok(source.map(|(from, zero, file_samples)| ClipSound {
        from,
        zero,
        file_samples,
        keys_from: c.content_at(c.start),
        end,
        clip,
    }))
}

pub(crate) fn sound_of_clip(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<SoundMix> {
    let missing = || Error::not_found(format!("no clip {id}"));
    let track = p
        .tracks(sheet_id)
        .at(p.tracks(sheet_id).find(id).ok_or_else(missing)?.track);
    let c = p.any_clip(sheet_id, id).ok_or_else(missing)?;
    let sample = |t: i64| p.fps().frame_to_sample(t - c.start, p.settings.sample_rate);
    let mut lanes = Vec::new();
    for pass in 0..mapped_streams(p, &c).map_or(1, |s| s.len()) {
        let Some(c) = pass_of(p, c, pass) else {
            continue;
        };
        let Some(sound) = clip_sound(p, track, c.view(), (c.start, c.end()))? else {
            continue;
        };
        let runs = sound.clip.runs(c.start, c.end().min(sound.end));
        let mut lane = Vec::new();
        for (x, y) in runs {
            push_clipped(
                &mut lane,
                sound.piece(p, x, sample(y) - sample(x)),
                sound.file_samples,
            );
        }
        lanes.push(lane);
    }
    Ok(SoundMix::of_lanes(lanes))
}

fn row_lanes(
    p: &Project,
    sheet_id: &SheetId,
    (ti, layer): (usize, usize),
    pass: usize,
    silent_fader: bool,
    (a, b): (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let s = &p.flat_settings();
    let sample = |t: i64| s.fps.frame_to_sample(t - a, s.sample_rate);
    let track = p.tracks(sheet_id).at(ti);
    let clips = track.row(layer).expect("a layer");
    let over = (layer > 0).then_some(track.clips);
    let fades = transitions::playing(p, track, |t| transitions::cross_fade(t).is_some());
    let mut two: [(Vec<AudioPiece>, i64); 2] = [(Vec::new(), a), (Vec::new(), a)];
    let mut on = 0;
    for c in clips {
        let (into, out_of) = transitions::beside(&fades, c);
        let Some(c) = pass_of(p, c, pass) else {
            continue;
        };
        let Some(audio) = c.heard_audio() else {
            continue;
        };
        let (ra, rb) = (c.start, c.end());
        if into.is_some_and(|f| f.before.is_some()) {
            on = 1 - on;
        }
        let start = into.map_or(ra, |f| f.frames.0);
        let end = out_of.map_or(rb, |f| f.frames.1);
        if start.max(a) >= end.min(b) {
            continue;
        }
        let head = into.map_or(start, |f| f.frames.1).min(end);
        let tail = out_of.map_or(end, |f| f.frames.0).max(head);
        let abs = |t: i64| s.fps.frame_to_sample(t, s.sample_rate);
        let fade = |f: Option<&transitions::Playing>, x: i64, falling: bool| {
            f.map(|f| {
                let (out_curve, in_curve) =
                    transitions::cross_fade_curves(f.transition).expect("plays");
                Fade {
                    at: abs(a) + sample(x) - abs(f.frames.0),
                    of: abs(f.frames.1) - abs(f.frames.0),
                    falling,
                    curve: if falling { out_curve } else { in_curve },
                }
            })
        };
        let mut own = clip_fades(c.view(), s.fps, s.sample_rate);
        own.extend(under_fades(over, c.view(), s.fps, s.sample_rate));
        let Some(sound) = clip_sound(p, track, c.view(), (start.max(a), end.min(b)))? else {
            continue;
        };
        let mut opening = true;
        let (lane, t) = &mut two[on];
        for (x, y, f, falling) in [
            (start, head, into, false),
            (head, tail, None, false),
            (tail, end, out_of, true),
        ] {
            let (x, y) = (x.max(a), y.min(b).min(sound.end));
            if y <= x {
                continue;
            }
            push_audio(
                lane,
                AudioPiece::Silence {
                    samples: sample(x) - sample(*t),
                },
            );
            let heard = &sound.clip;
            for (x, y) in heard.runs(x, y) {
                let mut piece = sound.piece(p, x, sample(y) - sample(x));
                if let AudioPiece::Source {
                    silent,
                    joined,
                    opens,
                    fade: cross,
                    edges,
                    isolation,
                    ..
                } = &mut piece
                {
                    *silent = silent_fader;
                    *joined = x > start.max(a) && heard.pace().steady(x - 1 - c.start) == Some(1);
                    *opens = opening;
                    *cross = fade(f, x, falling).map(Box::new);
                    *edges = (own.iter())
                        .map(|&(from, of, falling, curve)| Fade {
                            at: abs(a) + sample(x) - from,
                            of,
                            falling,
                            curve,
                        })
                        .collect();
                    *isolation = audio
                        .voice_isolation
                        .or(track.voice_isolation)
                        .and_then(|v| v.heard());
                }
                opening &= piece.samples() <= 0;
                push_clipped(lane, piece, sound.file_samples);
            }
            *t = y;
        }
    }
    let mut out = Vec::new();
    for (mut lane, t) in two {
        push_audio(
            &mut lane,
            AudioPiece::Silence {
                samples: sample(b) - sample(t),
            },
        );
        if lane.iter().any(|x| matches!(x, AudioPiece::Source { .. })) {
            out.push(lane);
        }
    }
    Ok(out)
}

fn sounds(p: &Project, sheet_id: &SheetId, t: TrackView<'_>, any_solo: bool) -> bool {
    if t.every_clip().all(|c| c.audio.is_none()) {
        return false;
    }
    let routed = p.compound_path.is_empty();
    let cued = routed && t.sends.iter().any(|s| s.pre && s.heard());
    let monitored = routed && p.monitor_track(sheet_id) == Some(t.id);
    let reaches =
        !routed || monitored || !t.outputs.is_empty() || t.sends.iter().any(BusSend::heard);
    reaches && (cued || p.in_mix(t, any_solo))
}

pub(super) fn lead_for(p: &Project, sheet_id: &SheetId, a: i64, fps: Rational) -> i64 {
    if a <= 0 {
        return 0;
    }
    let any_solo = p.any_solo(sheet_id);
    let mut lead = 0i64;
    let mut latest_before: Option<i64> = None;
    for track in p
        .tracks(sheet_id)
        .iter()
        .filter(|t| sounds(p, sheet_id, *t, any_solo))
    {
        let fades = transitions::playing(p, track, |t| transitions::cross_fade(t).is_some());
        let mut track_latest: Option<i64> = None;
        for c in track.every_clip() {
            let Some(audio) = c.heard_audio() else {
                continue;
            };
            let (into, out_of) = transitions::beside(&fades, c);
            let start = into.map_or(c.start, |f| f.frames.0);
            let end = out_of.map_or(c.end(), |f| f.frames.1);
            if start >= end || start >= a {
                continue;
            }
            track_latest = Some(track_latest.map_or(end, |prev| prev.max(end)));
            latest_before = Some(latest_before.map_or(end, |prev| prev.max(end)));
            if end > a
                && (audio
                    .plugins
                    .iter()
                    .any(vidcut_project::model::AudioPlugin::heard)
                    || audio
                        .reverb
                        .as_ref()
                        .is_some_and(vidcut_project::model::Reverb::heard)
                    || audio
                        .noise_reduction
                        .as_ref()
                        .is_some_and(vidcut_project::model::NoiseReduction::heard))
            {
                let want = vidcut_project::insert_memory::plugin_lead_frames(fps).min(a - start);
                lead = lead.max(want);
            }
        }
        if let Some(max_end) = track_latest.filter(|_| track.effects_in) {
            for ins in track.inserts.iter().filter(|i| i.heard()) {
                let want = vidcut_project::insert_memory::lead_frames(ins, fps);
                if want > 0 && max_end > a - want {
                    lead = lead.max(want);
                }
            }
        }
    }
    if let Some(max_end) = latest_before {
        for b in p.buses().iter() {
            let cued = b.sends.iter().any(|s| s.pre && s.heard());
            if !b.effects_in || (!p.bus_heard(b) && !cued) {
                continue;
            }
            for ins in b.inserts.iter().filter(|i| i.heard()) {
                let want = vidcut_project::insert_memory::lead_frames(ins, fps);
                if want > 0 && max_end > a - want {
                    lead = lead.max(want);
                }
            }
        }
    }
    lead.min(a)
}

pub(super) type PlannedAudio = (Vec<Vec<AudioPiece>>, Vec<LaneTrack>, Vec<Strip>);

pub(super) fn planned_audio(
    p: &Project,
    sheet_id: &SheetId,
    span: (i64, i64),
) -> Result<PlannedAudio> {
    let any_solo = p.any_solo(sheet_id);
    let routed = p.compound_path.is_empty();
    let buses = p.buses();
    let mut audio = Vec::new();
    let mut lanes = Vec::new();
    let mut strips = Vec::new();
    for (ti, track) in p.tracks(sheet_id).iter().enumerate() {
        if !sounds(p, sheet_id, track, any_solo) {
            continue;
        }
        let cued = routed && track.sends.iter().any(|s| s.pre && s.heard());
        let first = audio.len();
        audio.extend(track_lanes(
            p,
            sheet_id,
            ti,
            !cued && p.fader_silent(track),
            span,
        )?);
        if audio.len() == first {
            continue;
        }
        lanes.resize(
            audio.len(),
            LaneTrack {
                track: track.id,
                volume_db: p.fader_db(track),
            },
        );
        let mut strip = strip_for(p, track);
        strip.lanes.extend(first..audio.len());
        let source = (track.dynamics.as_ref())
            .filter(|d| d.heard() && d.compressor.on)
            .and_then(|d| d.sidechain.source()?.track());
        strip.key = source
            .map(|id| sidechain_of(p, sheet_id, id, span))
            .transpose()?;
        let live = p.in_mix(track, any_solo);
        strip.muted = !live;
        automated(p, track, &mut strip, span.0);
        strip.outputs = match routed {
            true => {
                let mut outs: Vec<usize> = (track.outputs.iter())
                    .filter(|_| live)
                    .filter_map(|&o| vidcut_project::model::Bus::position(&buses, o))
                    .collect();
                if live && p.monitor_track(sheet_id) == Some(track.id) {
                    outs.push(buses.len());
                }
                outs
            }
            false => vec![0],
        };
        strip.sends = (track.sends.iter())
            .filter(|s| routed && s.heard() && (live || s.pre))
            .flat_map(|s| {
                s.buses.iter().filter_map(|&target| {
                    Some(StripSend {
                        bus: vidcut_project::model::Bus::position(&buses, target)?,
                        gain_db: s.level_db,
                        pan: (track.format == TrackFormat::Mono).then_some(s.pan),
                        pre: s.pre,
                    })
                })
            })
            .collect();
        strips.push(strip);
    }
    Ok((audio, lanes, strips))
}

fn vca_curves(
    p: &Project,
    on: Option<VcaId>,
    from: i64,
) -> (
    Vec<vidcut_project::automation::Curve>,
    Vec<vidcut_project::automation::Curve>,
) {
    use vidcut_project::automation::{Curve, Param};
    use vidcut_project::model::{VCAS_MOST, Vca};
    let mut faders = Vec::new();
    let mut mutes = Vec::new();
    if !p.automation_on() {
        return (faders, mutes);
    }
    let s = p.flat_settings();
    let sample = |f: i64| s.fps.frame_to_sample(f - from, s.sample_rate);
    let vcas = p.vcas();
    let mut next = on;
    for _ in 0..VCAS_MOST {
        let Some(v) = next.and_then(|n| Vca::position(vcas, n)).map(|i| &vcas[i]) else {
            break;
        };
        if let Some(c) = Curve::of(
            v.automation.points(Param::Fader),
            Param::Fader.ramp(),
            sample,
        ) {
            faders.push(c);
        }
        if let Some(c) = Curve::of(v.automation.points(Param::Mute), Param::Mute.ramp(), sample) {
            mutes.push(c);
        }
        next = v.vca;
    }
    (faders, mutes)
}

fn automated(p: &Project, t: TrackView<'_>, strip: &mut Strip, from: i64) {
    let s = p.flat_settings();
    let sample = |f: i64| s.fps.frame_to_sample(f - from, s.sample_rate);
    use vidcut_project::automation::{Curve, Param};
    let auto = p.followed(t);
    let curve = |param: Param| Curve::of(auto.points(param), param.ramp(), sample);
    let (vca_static, _, _) = p.vca_static_level(t.vca);
    let (vca_faders, vca_mutes) = vca_curves(p, t.vca, from);
    if !auto.fader.is_empty() {
        strip.gain_db = vca_static.volume_db;
        strip.fader = curve(Param::Fader);
    } else if !vca_faders.is_empty() {
        strip.gain_db = t.volume_db + vca_static.volume_db;
    }
    strip.pan_curve = curve(Param::Pan).filter(|_| t.pan_on);
    strip.mute = curve(Param::Mute);
    strip.vca_faders = vca_faders;
    strip.vca_mutes = vca_mutes;
}

pub(super) fn planned_buses(
    p: &Project,
    sheet_id: &SheetId,
    span: (i64, i64),
) -> Result<Vec<BusMix>> {
    let buses = p.buses();
    let mut out = Vec::with_capacity(buses.len());
    for b in buses.iter() {
        let heard = (b.dynamics.as_ref()).filter(|d| d.bus_heard());
        let dynamics = heard.cloned();
        let source = heard
            .filter(|d| d.compressor.on)
            .and_then(|d| d.sidechain.source());
        let (key, key_bus) = match source {
            Some(BusOrTrack::Bus(src)) => {
                match vidcut_project::model::Bus::position(&buses, *src) {
                    Some(idx) => (None, Some(idx)),
                    None => (Some(SoundMix::of_lanes(Vec::new())), None),
                }
            }
            Some(BusOrTrack::Track(src)) => (Some(sidechain_of(p, sheet_id, *src, span)?), None),
            None => (None, None),
        };
        let (vca_static, _, _) = p.vca_static_level(b.vca);
        let (vca_faders, vca_mutes) = vca_curves(p, b.vca, span.0);
        let gain_db = b.volume_db + vca_static.volume_db;
        let silent = b.muted
            || vca_static.muted
            || (vca_faders.is_empty() && vidcut_project::fader::fader_silent(gain_db));
        let sends = b
            .sends
            .iter()
            .filter(|s| s.heard() && (!silent || s.pre))
            .flat_map(|s| {
                s.buses.iter().filter_map(|&target| {
                    Some(StripSend {
                        bus: vidcut_project::model::Bus::position(&buses, target)?,
                        gain_db: s.level_db,
                        pan: (b.format == TrackFormat::Mono).then_some(s.pan),
                        pre: s.pre,
                    })
                })
            })
            .collect();
        let (inserts, insert_slots): (Vec<_>, Vec<_>) = b
            .inserts
            .iter()
            .enumerate()
            .filter(|(_, i)| b.effects_in && i.heard())
            .map(|(idx, i)| (i.clone(), idx + 1))
            .unzip();
        out.push(BusMix {
            id: BusOrTrack::Bus(b.id),
            format: b.format,
            gain_db,
            silent,
            outputs: (b.outputs.iter())
                .filter_map(|&o| vidcut_project::model::Bus::position(&buses, o))
                .collect(),
            sends,
            pan: b.pan,
            vca_faders,
            vca_mutes,
            inserts,
            insert_slots,
            effects_order: b.effects_order,
            dynamics,
            key,
            key_bus,
        });
    }
    Ok(out)
}

fn sidechain_of(
    p: &Project,
    sheet_id: &SheetId,
    source: TrackId,
    span: (i64, i64),
) -> Result<SoundMix> {
    let Some(ti) = p.tracks(sheet_id).index_of(source) else {
        return Ok(SoundMix::of_lanes(Vec::new()));
    };
    let audio = track_lanes(p, sheet_id, ti, false, span)?;
    let lanes = vec![
        LaneTrack {
            track: p.tracks(sheet_id).at(ti).id,
            volume_db: 0.0,
        };
        audio.len()
    ];
    let strip = Strip {
        track: None,
        lanes: (0..audio.len()).collect(),
        pan: 0.0,
        law: PanLaw::Stereo,
        gain_db: 0.0,
        format: None,
        insert_slots: Vec::new(),
        ..strip_for(p, p.tracks(sheet_id).at(ti))
    };
    Ok(SoundMix {
        audio,
        strips: vec![strip],
        buses: Vec::new(),
        ducking: crate::render::ducking::planned(p, sheet_id, &lanes, span)?,
        lead: 0,
    })
}

pub(crate) fn levelled_tracks(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[TrackId],
    (a, b): (i64, i64),
) -> Result<SoundMix> {
    let any_solo = p.any_solo(sheet_id);
    let mut mix = SoundMix::default();
    for (ti, t) in p.tracks(sheet_id).iter().enumerate() {
        if !ids.contains(&t.id) || !p.audible(t, any_solo) {
            continue;
        }
        let first = mix.audio.len();
        mix.audio
            .extend(track_lanes(p, sheet_id, ti, false, (a, b))?);
        let mut strip = strip_for(p, t);
        strip.lanes.extend(first..mix.audio.len());
        automated(p, t, &mut strip, a);
        mix.strips.push(strip);
    }
    Ok(mix)
}

fn strip_for(p: &Project, t: TrackView<'_>) -> Strip {
    let (inserts, insert_slots): (Vec<_>, Vec<_>) = t
        .inserts
        .iter()
        .enumerate()
        .filter(|(_, i)| t.effects_in && i.heard())
        .map(|(idx, i)| (i.clone(), idx + 1))
        .unzip();
    Strip {
        track: Some(t.id),
        leveler: t
            .dialogue_leveler
            .filter(vidcut_project::model::DialogueLeveler::heard)
            .filter(|_| vidcut_project::leveler::fits(t.format)),
        inserts,
        insert_slots,
        dynamics: (t.dynamics.as_ref()).filter(|d| d.heard()).cloned(),
        equalizer: t.equalizer.clone().filter(|e| e.heard()),
        effects_order: t.effects_order,
        trim_db: t.trim_db,
        polarity: t.polarity,
        pan: t.heard_pan(),
        law: PanLaw::of(t.format),
        gain_db: p.fader_db(t),
        format: Some(t.format),
        adc: t.adc,
        ..Strip::default()
    }
}

fn played(m: &Media, c: &Clip, audio: &ClipAudio, format: TrackFormat) -> Option<Heard> {
    let mut channels = m.info.heard(audio);
    if !c.sound_channels.is_empty() {
        let cap = format.channels() as u32;
        let (chs, slots): (Vec<u32>, Vec<u32>) = channels
            .into_iter()
            .zip(c.sound_channels.iter().copied())
            .filter(|&(_, slot)| slot < cap)
            .unzip();
        return Some(Heard {
            channels: chs,
            format,
            slots,
        });
    }
    channels.truncate(format.channels());
    let all = u32::from(m.info.stream_channels(audio.stream).max(1));
    let whole = channels.len() <= 2 && channels == (0..all).collect::<Vec<_>>();
    (!whole || !format.spreads_mono()).then(|| Heard {
        channels,
        format,
        slots: Vec::new(),
    })
}

fn file_of(m: &Media, c: &Clip, audio: &ClipAudio, format: TrackFormat) -> SoundSource {
    let (path, origin) = origin_of(m);
    SoundSource::File(Box::new(SoundFile {
        media: m.id,
        path,
        stream: audio.stream,
        heard: played(m, c, audio, format),
        origin,
    }))
}

fn source_sample(p: &Project, c: Timed<&Clip>, x: i64) -> i64 {
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    vidcut_project::pace::ClipPlay::heard_of(p, &c)
        .sample_at((x - c.start) as f64, fps, rate)
        .round() as i64
}

impl ClipSound<'_> {
    fn piece(&self, p: &Project, x: i64, samples: i64) -> AudioPiece {
        let c = self.clip.view();
        if c.speed_at(x) == 0.0 {
            return AudioPiece::Silence { samples };
        }
        let audio = c.audio.as_ref().expect("has audio");
        let (fps, rate) = (p.fps(), p.settings.sample_rate);
        let per_frame = f64::from(rate) / fps.as_f64();
        let since = fps.frame_to_sample(x, rate) - fps.frame_to_sample(c.start, rate);
        let keyed_at = fps.frame_to_sample(self.keys_from, rate) as f64 + since as f64;
        let keyed = audio.is_keyed().then(|| {
            Box::new(Keyed {
                keys: audio.gain_keys.clone(),
                per_frame,
                at: keyed_at,
            })
        });
        let pan_keyed = (audio.pan_on && audio.is_pan_keyed()).then(|| {
            Box::new(Keyed {
                keys: audio.pan_keys.clone(),
                per_frame,
                at: keyed_at,
            })
        });
        let (plugins, plugin_slots): (Vec<_>, Vec<_>) = audio
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, x)| x.heard())
            .map(|(idx, x)| (x.clone(), idx))
            .unzip();
        AudioPiece::Source {
            from: self.from.clone(),
            source_sample: source_sample(p, c, x) - self.zero,
            samples,
            gain_db: if keyed.is_some() { 0.0 } else { audio.gain_db },
            silent: false,
            speed: c.pace().rate(x - c.start),
            joined: false,
            elastic_wave: audio.elastic_wave,
            opens: false,
            fade: None,
            edges: Box::default(),
            isolation: None,
            keyed,
            pan: if pan_keyed.is_some() {
                0.0
            } else {
                audio.heard_pan()
            },
            pan_keyed,
            equalizer: audio
                .equalizer
                .clone()
                .filter(vidcut_project::model::Equalizer::heard)
                .map(Box::new),
            leveler: audio
                .dialogue_leveler
                .filter(vidcut_project::model::DialogueLeveler::heard)
                .map(Box::new),
            compressor: audio
                .compressor
                .filter(vidcut_project::model::ClipCompressor::heard)
                .map(Box::new),
            noise_reduction: audio
                .noise_reduction
                .filter(vidcut_project::model::NoiseReduction::heard)
                .map(Box::new),
            reverb: audio
                .reverb
                .filter(vidcut_project::model::Reverb::heard)
                .map(Box::new),
            plugins: plugins.into_boxed_slice(),
            clip: Some(c.id),
            plugin_slots: plugin_slots.into_boxed_slice(),
        }
    }
}
