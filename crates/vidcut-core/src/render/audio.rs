use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{
    BusSend, Clip, ClipAudio, Clips, CompoundTarget, DuckDetect, Keyframe, Media, MediaFile,
    OpenCompound, Project, TrackFormat, TrackKind, TrackView,
};
use crate::otio::transitions;
use crate::time::Rational;

use super::plan::LaneTrack;
use super::sounds::MixParts;
use super::video::{found, origin_of, zero_i64};

/// The mix of a track: its lanes. The mix goes through the track's Dialogue
/// Leveler, its inserts, its Dynamics, its equalizer, its pan and its fader,
/// in that order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Strip {
    /// The track that this strip belongs to, as `A1`. Left out for
    /// sidechains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// The lanes of the plan's `audio` that it mixes: its track's own.
    pub lanes: Vec<usize>,
    /// The Dialogue Leveler of its track. It runs on the whole mix, across
    /// the edges and gaps of the clips. Left out when it is not heard, and
    /// on a track of more than two channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leveler: Option<crate::model::DialogueLeveler>,
    /// The effects on the inserts of its track that are heard, in their
    /// order. They run on the whole mix, across the edges and gaps of the
    /// clips. Left out when there are none, and while Effects In is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<crate::model::Insert>,
    /// The Dynamics of its track. Left out when they are not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<crate::model::TrackDynamics>,
    /// The sound that its Compressor reads, the Sidechain: that of the source
    /// track, after the volume of its clips. The strip has none of the mute,
    /// fader or pan of the track, and its Dynamics read their own sound. Left
    /// out without a Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SoundMix>,
    /// The equalizer of its track. Left out when it is not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<crate::model::TrackEqualizer>,
    /// The order of the inserts, the Dynamics and the equalizer of its track.
    /// Left out for `fx_dy_eq`, the usual order.
    #[serde(
        default,
        skip_serializing_if = "crate::model::EffectsOrder::is_default"
    )]
    pub effects_order: crate::model::EffectsOrder,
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
    pub fader: Option<crate::automation::Curve>,
    /// The pan of its track over time, from its automation, in place of
    /// `pan`. Left out when its track has no pan points, and when its pan
    /// is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_curve: Option<crate::automation::Curve>,
    /// Where the automation of its track mutes it: at 1. Only its sends
    /// with `pre` get its sound there. Left out when its track has no mute
    /// points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<crate::automation::Curve>,
    /// The automated fader curves of the VCAs above this strip, summed in dB
    /// with `gain_db` and `fader`. Left out when none of its VCAs has fader
    /// points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_faders: Vec<crate::automation::Curve>,
    /// The automated mute curves of the VCAs above this strip: 1 mutes the
    /// strip. Left out when none of its VCAs has mute points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_mutes: Vec<crate::automation::Curve>,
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
    /// Its id, as `B2`.
    pub id: String,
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
    pub vca_faders: Vec<crate::automation::Curve>,
    /// The automated mute curves of the VCAs above this bus: 1 mutes the
    /// bus. Left out when none of its VCAs has mute points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vca_mutes: Vec<crate::automation::Curve>,
    /// The effects on its inserts that are heard, in their order. Left out
    /// when there are none, and while Effects In is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<crate::model::Insert>,
    /// The order of its inserts and its Dynamics. Left out for `fx_dy_eq`,
    /// the usual order.
    #[serde(
        default,
        skip_serializing_if = "crate::model::EffectsOrder::is_default"
    )]
    pub effects_order: crate::model::EffectsOrder,
    /// Its Dynamics. Left out when they are not heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<crate::model::TrackDynamics>,
    /// The sound of a track that its Compressor reads, the Sidechain. Left
    /// out without a track Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SoundMix>,
    /// The bus that its Compressor reads, as an index of the plan's `buses`.
    /// Left out without a bus Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_bus: Option<usize>,
}

pub(super) fn is_first(bus: &usize) -> bool {
    *bus == 0
}

pub(super) fn no_lead(lead: &i64) -> bool {
    *lead == 0
}

pub fn bus_order(targets: &[Vec<usize>]) -> Option<Vec<usize>> {
    let mut feeds = vec![0usize; targets.len()];
    for &t in targets.iter().flatten() {
        *feeds.get_mut(t)? += 1;
    }
    let mut ready: Vec<usize> = (0..targets.len())
        .rev()
        .filter(|&i| feeds[i] == 0)
        .collect();
    let mut out = Vec::with_capacity(targets.len());
    while let Some(i) = ready.pop() {
        out.push(i);
        for &t in &targets[i] {
            feeds[t] -= 1;
            if feeds[t] == 0 {
                ready.push(t);
            }
        }
    }
    (out.len() == targets.len()).then_some(out)
}

/// A mix of its own inside the plan: the sound of a compound clip or of a
/// nested timeline, or the sound that a Sidechain or a ducking reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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

/// The gain of a ducked lane over the plan's samples. The times are in
/// samples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Dip {
    pub amount_db: f64,
    pub lookahead: f64,
    pub rise: f64,
    pub hold: f64,
    pub recovery: f64,
    /// Where a source is active, in samples of the plan, sorted and apart.
    /// Empty until the sources are heard (`duck::hear`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<(i64, i64)>,
    /// By level: the gain moves in blocks of 10 ms from the start of the
    /// timeline. Left out by speech.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<DipGrid>,
    #[serde(skip)]
    pub steps: Option<Arc<crate::duck::Steps>>,
}

/// Where the blocks of a ducking by level are.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DipGrid {
    /// The sample of the timeline at the plan's first sample.
    pub at: i64,
    /// The samples in one second.
    pub rate: u32,
}

impl Dip {
    pub fn heard(&mut self, active: Vec<(i64, i64)>) {
        self.active = active;
        self.steps = self.grid.map(|g| Arc::new(crate::duck::Steps::of(self, g)));
    }

    pub fn gain_db(&self, s: i64) -> f64 {
        match &self.steps {
            Some(steps) => 20.0 * steps.gain(s).log10(),
            None => self.smooth_db(s),
        }
    }

    fn smooth_db(&self, s: i64) -> f64 {
        let x = s as f64;
        let (rise, recovery) = (self.rise.max(1.0), self.recovery.max(1.0));
        let after = self.hold + recovery;
        let first = self.active.partition_point(|&(_, b)| b as f64 + after <= x);
        let mut db = 0.0f64;
        for &(a, b) in &self.active[first..] {
            let (a, b) = (a as f64, b as f64);
            let fall = a - self.lookahead - rise;
            if x < fall {
                break;
            }
            let g = if x < a - self.lookahead {
                (1.0 - (std::f64::consts::PI * (x - fall) / rise).cos()) / 2.0
            } else if x < b + self.hold {
                1.0
            } else {
                (1.0 + (std::f64::consts::PI * (x - b - self.hold) / recovery).cos()) / 2.0
            };
            db = db.min(-self.amount_db * g);
        }
        db
    }

    pub fn gain(&self, s: i64) -> f32 {
        if let Some(steps) = &self.steps {
            return steps.gain(s) as f32;
        }
        let db = self.smooth_db(s);
        if db == 0.0 {
            1.0
        } else {
            10f64.powf(db / 20.0) as f32
        }
    }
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
        let most = u16::from(crate::model::ADAPTIVE_MOST);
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
    pub media: String,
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
        #[serde(default, skip_serializing_if = "crate::model::ElasticWave::is_off")]
        elastic_wave: crate::model::ElasticWave,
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
        equalizer: Option<Box<crate::model::Equalizer>>,
        /// Its clip's Dialogue Leveler, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leveler: Option<Box<crate::model::DialogueLeveler>>,
        /// Its clip's compressor, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compressor: Option<Box<crate::model::ClipCompressor>>,
        /// Its clip's Noise Reduction, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noise_reduction: Option<Box<crate::model::NoiseReduction>>,
        /// Its clip's Reverb, left out when it changes nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverb: Option<Box<crate::model::Reverb>>,
        /// Its clip's audio plugins that are on, in order.
        #[serde(
            default,
            skip_serializing_if = "<[crate::model::AudioPlugin]>::is_empty"
        )]
        plugins: Box<[crate::model::AudioPlugin]>,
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
    pub fn db_at(&self, sample: f64) -> f64 {
        crate::keyframes::value_at(&self.keys, sample / self.per_frame).map_or(0.0, |v| {
            v.clamp(*crate::validate::GAIN.start(), *crate::validate::GAIN.end())
        })
    }

    pub fn gain(&self, sample: f64) -> f32 {
        10f64.powf(self.db_at(sample) / 20.0) as f32
    }

    pub fn pan_at(&self, sample: f64) -> f64 {
        crate::keyframes::value_at(&self.keys, sample / self.per_frame).map_or(0.0, |v| {
            v.clamp(*crate::validate::PAN.start(), *crate::validate::PAN.end())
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

/// How a fade's gain goes with its share `x` of the way (0 to 1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Curve {
    /// Cross Fade +3 dB: the square root of `x`, so the two sounds keep
    /// their power together.
    #[serde(rename = "+3 dB")]
    Plus3Db,
    /// Cross Fade 0 dB: `x`.
    #[serde(rename = "0 dB")]
    ZeroDb,
    /// Cross Fade -3 dB: `x` to the power of 1.5.
    #[serde(rename = "-3 dB")]
    Minus3Db,
    /// A clip's fade: `x` to this power.
    #[serde(rename = "power")]
    Power(f64),
    /// Under a clip's fade on a layer above: one less `x` to this power.
    /// The second value tells the clip above. Its fades act together: one
    /// less the product of their gains.
    #[serde(rename = "under")]
    Under(f64, u32),
}

impl Curve {
    pub fn gain(self, x: f64) -> f64 {
        match self {
            Self::Plus3Db => x.sqrt(),
            Self::ZeroDb => x,
            Self::Minus3Db => x * x.sqrt(),
            Self::Power(_) if x >= 1.0 => 1.0,
            Self::Power(_) if x <= 0.0 => 0.0,
            Self::Power(k) => x.powf(k),
            Self::Under(..) if x >= 1.0 => 0.0,
            Self::Under(..) if x <= 0.0 => 1.0,
            Self::Under(k, _) => 1.0 - x.powf(k),
        }
    }
}

fn clip_fades(c: &Clip, fps: Rational, rate: u32) -> Vec<(i64, i64, bool, Curve)> {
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

    pub fn is_stereo(&self) -> bool {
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

    pub fn mix_mut(&mut self) -> Option<&mut Arc<SoundMix>> {
        match self {
            Self::Source {
                from: SoundSource::Mix(m),
                ..
            } => Some(m),
            _ => None,
        }
    }
}

pub fn heard_audio(c: &Clip) -> Option<&ClipAudio> {
    (c.audio.as_ref()).filter(|a| !a.muted && (c.enabled || c.compound.is_none()))
}

fn project_inside(p: &Project, t: TrackView<'_>, c: &Clip) -> Result<Option<Project>> {
    let Some(k) = p.clip_compound(c) else {
        return Ok(None);
    };
    let mut inner = p.clone();
    if !crate::ops::nested::is_nested(p, &k.id) {
        let mut tracks = crate::ops::compound::played_tracks(k, c, TrackKind::Audio);
        for ti in (0..tracks.len()).filter(|_| k.multicam) {
            tracks.head_mut(ti).format = t.format;
            if !c.sound_channels.is_empty() {
                tracks
                    .track_mut(ti)
                    .clips()
                    .each(|_| true, |x| x.sound_channels.clone_from(&c.sound_channels));
            }
        }
        inner.compound_path = vec![OpenCompound {
            compound: k.id.clone(),
            target: CompoundTarget::Pooled {
                compound: k.id.clone(),
            },
        }];
        inner.tracks = tracks;
        return Ok(Some(inner));
    }
    inner.compound_path.clear();
    if inner.checked_out_timeline() == Some(k.id.as_str()) {
        return Ok(None);
    }
    let timelines: HashSet<String> = inner.timelines.iter().map(|t| t.id.clone()).collect();
    inner.compounds.retain(|k| !timelines.contains(&k.id));
    inner.open_timeline(&k.id)?;
    if let Some(t) = inner.timeline_mut() {
        t.monitor = None;
    }
    crate::ops::nested::synced(&mut inner);
    Ok(Some(inner))
}

fn mix_inside(
    p: &Project,
    t: TrackView<'_>,
    c: &Clip,
    (from, to): (i64, i64),
) -> Result<Option<(SoundSource, i64)>> {
    let s = p.flat_settings();
    let sample = |f: i64| s.fps.frame_to_sample(f, s.sample_rate);
    let reach = (c.runs(from, to).into_iter())
        .filter_map(|(x, y)| {
            let speed = c.pace().rate(x - c.start);
            let first = source_sample(p, c, x);
            let last = first + ((sample(y) - sample(x)) as f64 * speed).round() as i64;
            (speed != 0.0).then_some((first.min(last), first.max(last)))
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let Some((first, last)) = reach.filter(|r| r.1 > 0) else {
        return Ok(None);
    };
    let Some(inner) = project_inside(p, t, c)? else {
        return Ok(None);
    };
    let fps = inner.fps();
    let frame = |sample: i64| sample as f64 * fps.as_f64() / f64::from(s.sample_rate);
    let a = (frame(first).floor() as i64).max(0);
    let b = (frame(last).ceil() as i64).max(a + 1);
    let (mut mix, lead) = super::plan::sound_mix(&inner, a, b)?;
    if mix.audio.is_empty() {
        return Ok(None);
    }
    if !inner.compound_path.is_empty() {
        for bus in &mut mix.buses {
            bus.format = t.format;
        }
    }
    let zero = fps.frame_to_sample(a - lead, s.sample_rate);
    Ok(Some((SoundSource::Mix(Arc::new(mix)), zero)))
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
    c: &Clip,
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
    ti: usize,
    silent: bool,
    span: (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let track = p.tracks.at(ti);
    let mut out = Vec::new();
    for layer in 0..=track.layers.len() {
        let passes = (track.row(layer).into_iter().flatten())
            .filter_map(|c| Some(mapped_streams(p, c)?.len()))
            .fold(1, usize::max);
        for pass in 0..passes {
            out.extend(row_lanes(p, (ti, layer), pass, silent, span)?);
        }
    }
    Ok(out)
}

fn mapped_streams(p: &Project, c: &Clip) -> Option<Vec<crate::multicam::Stream>> {
    if c.sound_channels.is_empty() {
        return None;
    }
    let m = p.media(&c.media)?;
    Some(crate::multicam::streams_of(&m.info, &c.sound_channels))
}

fn pass_of<'a>(p: &Project, c: &'a Clip, pass: usize) -> Option<Cow<'a, Clip>> {
    let Some(streams) = mapped_streams(p, c) else {
        return (pass == 0).then_some(Cow::Borrowed(c));
    };
    let several = streams.len() > 1;
    let (stream, channels, slots) = streams.into_iter().nth(pass)?;
    let mut c = c.clone();
    if let Some(a) = c.audio.as_mut() {
        (a.stream, a.channels) = (stream, channels);
    }
    let moved = (slots.iter().enumerate()).any(|(i, &s)| s != i as u32);
    c.sound_channels = match several || moved {
        true => slots,
        false => Vec::new(),
    };
    Some(Cow::Owned(c))
}

struct ClipSound<'a> {
    clip: Cow<'a, Clip>,
    from: SoundSource,
    zero: i64,
    keys_from: i64,
    end: i64,
}

fn clip_sound<'a>(
    p: &Project,
    t: TrackView<'_>,
    c: &'a Clip,
    (from, to): (i64, i64),
) -> Result<Option<ClipSound<'a>>> {
    let Some(audio) = c.audio.as_ref() else {
        return Ok(None);
    };
    let clip = c.heard();
    let file = match c.compound.is_some() {
        true => None,
        false => Some(found(p.media(&c.media), &c.media)?),
    };
    let end = match (&clip, file) {
        (Cow::Borrowed(_), _) => i64::MAX,
        (Cow::Owned(h), Some(m)) => h.start + p.media_limit(m) - h.source_in,
        (Cow::Owned(h), None) => {
            let frames = p.clip_compound(c).map_or(0, |k| p.compound_frames(k));
            h.start + frames - h.source_in
        }
    };
    let source = match file {
        Some(m) => Some((file_of(m, &clip, audio, t.format), 0)),
        None => mix_inside(p, t, &clip, (from, to.min(end)))?,
    };
    Ok(source.map(|(from, zero)| ClipSound {
        from,
        zero,
        keys_from: c.content_at(c.start),
        end,
        clip,
    }))
}

pub fn sound_of_clip(p: &Project, id: &str) -> Result<SoundMix> {
    let missing = || Error::not_found(format!("no clip {id}"));
    let track = p.tracks.at(p.tracks.find(id).ok_or_else(missing)?.track);
    let c = p.any_clip(id).ok_or_else(missing)?;
    let sample = |t: i64| p.fps().frame_to_sample(t - c.start, p.settings.sample_rate);
    let mut lanes = Vec::new();
    for pass in 0..mapped_streams(p, c).map_or(1, |s| s.len()) {
        let Some(c) = pass_of(p, c, pass) else {
            continue;
        };
        let Some(sound) = clip_sound(p, track, &c, (c.start, c.end()))? else {
            continue;
        };
        let runs = sound.clip.runs(c.start, c.end().min(sound.end));
        let pieces = runs.into_iter();
        lanes.push(
            pieces
                .map(|(x, y)| sound.piece(p, x, sample(y) - sample(x)))
                .collect(),
        );
    }
    Ok(SoundMix::of_lanes(lanes))
}

fn row_lanes(
    p: &Project,
    (ti, layer): (usize, usize),
    pass: usize,
    silent_fader: bool,
    (a, b): (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let s = &p.flat_settings();
    let sample = |t: i64| s.fps.frame_to_sample(t - a, s.sample_rate);
    let track = p.tracks.at(ti);
    let clips = track.row(layer).expect("a layer");
    let over = (layer > 0).then_some(track.clips);
    let fades = transitions::playing(p, track, |t| transitions::cross_fade(t).is_some());
    let fade_of = |c: &Clip, into: bool| {
        fades.iter().find(|f| {
            let side = if into { f.after } else { f.before };
            side.is_some_and(|x| std::ptr::eq(x, c))
        })
    };
    let mut two: [(Vec<AudioPiece>, i64); 2] = [(Vec::new(), a), (Vec::new(), a)];
    let mut on = 0;
    for c in clips {
        let (into, out_of) = (fade_of(c, true), fade_of(c, false));
        let Some(c) = pass_of(p, c, pass) else {
            continue;
        };
        let Some(audio) = heard_audio(&c) else {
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
        let mut own = clip_fades(&c, s.fps, s.sample_rate);
        own.extend(under_fades(over, &c, s.fps, s.sample_rate));
        let Some(sound) = clip_sound(p, track, &c, (start.max(a), end.min(b)))? else {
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
                push_audio(lane, piece);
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

fn sounds(p: &Project, t: TrackView<'_>, any_solo: bool) -> bool {
    if t.every_clip().all(|c| c.audio.is_none()) {
        return false;
    }
    let routed = p.compound_path.is_empty();
    let cued = routed && t.sends.iter().any(|s| s.pre && s.heard());
    let monitored = routed && p.monitor_track() == Some(t.id.as_str());
    let reaches =
        !routed || monitored || !t.outputs.is_empty() || t.sends.iter().any(BusSend::heard);
    reaches && (cued || p.in_mix(t, any_solo))
}

pub(super) fn lead_for(p: &Project, a: i64, fps: Rational) -> i64 {
    if a <= 0 {
        return 0;
    }
    let any_solo = p.any_solo();
    let mut lead = 0i64;
    let mut latest_before: Option<i64> = None;
    for track in p.tracks.iter().filter(|t| sounds(p, *t, any_solo)) {
        let fades = transitions::playing(p, track, |t| transitions::cross_fade(t).is_some());
        let mut track_latest: Option<i64> = None;
        for c in track.every_clip() {
            let Some(audio) = heard_audio(c) else {
                continue;
            };
            let into = fades
                .iter()
                .find(|f| f.after.is_some_and(|x| std::ptr::eq(x, c)));
            let out_of = fades
                .iter()
                .find(|f| f.before.is_some_and(|x| std::ptr::eq(x, c)));
            let start = into.map_or(c.start, |f| f.frames.0);
            let end = out_of.map_or(c.end(), |f| f.frames.1);
            if start >= end || start >= a {
                continue;
            }
            track_latest = Some(track_latest.map_or(end, |prev| prev.max(end)));
            latest_before = Some(latest_before.map_or(end, |prev| prev.max(end)));
            if end > a
                && (audio.plugins.iter().any(crate::model::AudioPlugin::heard)
                    || audio
                        .reverb
                        .as_ref()
                        .is_some_and(crate::model::Reverb::heard)
                    || audio
                        .noise_reduction
                        .as_ref()
                        .is_some_and(crate::model::NoiseReduction::heard))
            {
                let want = crate::ops::inserts::plugin_lead_frames(fps).min(a - start);
                lead = lead.max(want);
            }
        }
        if let Some(max_end) = track_latest.filter(|_| track.effects_in) {
            for ins in track.inserts.iter().filter(|i| i.heard()) {
                let want = crate::ops::inserts::lead_frames(ins, fps);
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
                let want = crate::ops::inserts::lead_frames(ins, fps);
                if want > 0 && max_end > a - want {
                    lead = lead.max(want);
                }
            }
        }
    }
    lead.min(a)
}

pub(super) type PlannedAudio = (Vec<Vec<AudioPiece>>, Vec<LaneTrack>, Vec<Strip>);

pub(super) fn planned_audio(p: &Project, span: (i64, i64)) -> Result<PlannedAudio> {
    let any_solo = p.any_solo();
    let routed = p.compound_path.is_empty();
    let buses = p.buses();
    let mut audio = Vec::new();
    let mut lanes = Vec::new();
    let mut strips = Vec::new();
    for (ti, track) in p.tracks.iter().enumerate() {
        if !sounds(p, track, any_solo) {
            continue;
        }
        let cued = routed && track.sends.iter().any(|s| s.pre && s.heard());
        let first = audio.len();
        audio.extend(track_lanes(p, ti, !cued && p.fader_silent(track), span)?);
        if audio.len() == first {
            continue;
        }
        lanes.resize(
            audio.len(),
            LaneTrack {
                track: track.id.clone(),
                volume_db: p.fader_db(track),
            },
        );
        let mut strip = strip_for(p, track);
        strip.lanes.extend(first..audio.len());
        let source = (strip.dynamics.as_ref())
            .filter(|d| d.compressor.on)
            .and_then(|d| d.sidechain.source());
        strip.key = source.map(|id| sidechain_of(p, id, span)).transpose()?;
        let live = p.in_mix(track, any_solo);
        strip.muted = !live;
        automated(p, track, &mut strip, span.0);
        strip.outputs = match routed {
            true => {
                let mut outs: Vec<usize> = (track.outputs.iter())
                    .filter(|_| live)
                    .filter_map(|o| crate::model::Bus::position(&buses, o))
                    .collect();
                if live && p.monitor_track() == Some(track.id.as_str()) {
                    outs.push(buses.len());
                }
                outs
            }
            false => vec![0],
        };
        strip.sends = (track.sends.iter())
            .filter(|s| routed && s.heard() && (live || s.pre))
            .flat_map(|s| {
                s.buses.iter().filter_map(|target| {
                    Some(StripSend {
                        bus: crate::model::Bus::position(&buses, target)?,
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
    on: Option<&str>,
    from: i64,
) -> (Vec<crate::automation::Curve>, Vec<crate::automation::Curve>) {
    use crate::automation::{Curve, Param};
    use crate::model::{VCAS_MOST, Vca};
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
        let Some(v) = next
            .and_then(|id| Vca::position(vcas, id))
            .map(|i| &vcas[i])
        else {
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
        next = v.vca.as_deref();
    }
    (faders, mutes)
}

fn automated(p: &Project, t: TrackView<'_>, strip: &mut Strip, from: i64) {
    let s = p.flat_settings();
    let sample = |f: i64| s.fps.frame_to_sample(f - from, s.sample_rate);
    use crate::automation::{Curve, Param};
    let auto = p.followed(t);
    let curve = |param: Param| Curve::of(auto.points(param), param.ramp(), sample);
    let (vca_static, _, _) = p.vca_static_level(t.vca.as_deref());
    let (vca_faders, vca_mutes) = vca_curves(p, t.vca.as_deref(), from);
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

pub(super) fn planned_buses(p: &Project, span: (i64, i64)) -> Result<Vec<BusMix>> {
    let buses = p.buses();
    let mut out = Vec::with_capacity(buses.len());
    for b in buses.iter() {
        let dynamics = b
            .dynamics
            .clone()
            .filter(crate::model::TrackDynamics::bus_heard);
        let source = dynamics
            .as_ref()
            .filter(|d| d.compressor.on)
            .and_then(|d| d.sidechain.source())
            .map(str::to_string);
        let (key, key_bus) = match source.as_deref() {
            Some(src) => match crate::model::Bus::position(&buses, src) {
                Some(idx) => (None, Some(idx)),
                None => (Some(sidechain_of(p, src, span)?), None),
            },
            None => (None, None),
        };
        let (vca_static, _, _) = p.vca_static_level(b.vca.as_deref());
        let (vca_faders, vca_mutes) = vca_curves(p, b.vca.as_deref(), span.0);
        let gain_db = b.volume_db + vca_static.volume_db;
        let silent = b.muted
            || vca_static.muted
            || (vca_faders.is_empty() && crate::validate::fader_silent(gain_db));
        let sends = b
            .sends
            .iter()
            .filter(|s| s.heard() && (!silent || s.pre))
            .flat_map(|s| {
                s.buses.iter().filter_map(|target| {
                    Some(StripSend {
                        bus: crate::model::Bus::position(&buses, target)?,
                        gain_db: s.level_db,
                        pan: (b.format == TrackFormat::Mono).then_some(s.pan),
                        pre: s.pre,
                    })
                })
            })
            .collect();
        out.push(BusMix {
            id: b.id(),
            format: b.format,
            gain_db,
            silent,
            outputs: (b.outputs.iter())
                .filter_map(|o| crate::model::Bus::position(&buses, o))
                .collect(),
            sends,
            pan: b.pan,
            vca_faders,
            vca_mutes,
            inserts: (b.inserts.iter())
                .filter(|i| b.effects_in && i.heard())
                .cloned()
                .collect(),
            effects_order: b.effects_order,
            dynamics,
            key,
            key_bus,
        });
    }
    Ok(out)
}

fn sidechain_of(p: &Project, source: &str, span: (i64, i64)) -> Result<SoundMix> {
    let Some(ti) = p.track_index(source) else {
        return Ok(SoundMix::of_lanes(Vec::new()));
    };
    let audio = track_lanes(p, ti, false, span)?;
    let lanes = vec![
        LaneTrack {
            track: source.to_string(),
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
        ..strip_for(p, p.tracks.at(ti))
    };
    Ok(SoundMix {
        audio,
        strips: vec![strip],
        buses: Vec::new(),
        ducking: crate::duck::planned(p, &lanes, span)?,
        lead: 0,
    })
}

pub(crate) fn levelled_tracks(p: &Project, ids: &[String], (a, b): (i64, i64)) -> Result<SoundMix> {
    let any_solo = p.any_solo();
    let mut mix = SoundMix {
        audio: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        ducking: Vec::new(),
        lead: 0,
    };
    for (ti, t) in p.tracks.iter().enumerate() {
        if !ids.contains(&t.id) || !p.audible(t, any_solo) {
            continue;
        }
        let first = mix.audio.len();
        mix.audio.extend(track_lanes(p, ti, false, (a, b))?);
        let mut strip = strip_for(p, t);
        strip.lanes.extend(first..mix.audio.len());
        automated(p, t, &mut strip, a);
        mix.strips.push(strip);
    }
    Ok(mix)
}

fn strip_for(p: &Project, t: TrackView<'_>) -> Strip {
    Strip {
        track: Some(t.id.clone()),
        leveler: t
            .dialogue_leveler
            .filter(crate::model::DialogueLeveler::heard)
            .filter(|_| crate::leveler::fits(t.format)),
        inserts: (t.inserts.iter())
            .filter(|i| t.effects_in && i.heard())
            .cloned()
            .collect(),
        dynamics: t
            .dynamics
            .clone()
            .filter(crate::model::TrackDynamics::heard),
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
        media: m.id.clone(),
        path,
        stream: audio.stream,
        heard: played(m, c, audio, format),
        origin,
    }))
}

fn source_sample(p: &Project, c: &Clip, x: i64) -> i64 {
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    let per_frame = f64::from(rate) / fps.as_f64();
    let since = fps.frame_to_sample(x, rate) - fps.frame_to_sample(c.start, rate);
    if c.speed.is_none() {
        return fps.frame_to_sample(c.source_at(x), rate) + (c.phase * per_frame).round() as i64;
    }
    let first = fps.frame_to_sample(c.source_in, rate);
    if c.constant_speed().is_some() {
        let at = (c.phase + c.pace().sound(0.0)) * per_frame;
        return first + (at + since as f64 * c.speed_at(x)).round() as i64;
    }
    let at = c.phase + (c.pace()).sound_in(x - c.start, since as f64 / per_frame);
    first + (at * per_frame).round() as i64
}

impl ClipSound<'_> {
    fn piece(&self, p: &Project, x: i64, samples: i64) -> AudioPiece {
        let c = &*self.clip;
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
                .filter(crate::model::Equalizer::heard)
                .map(Box::new),
            leveler: audio
                .dialogue_leveler
                .filter(crate::model::DialogueLeveler::heard)
                .map(Box::new),
            compressor: audio
                .compressor
                .filter(crate::model::ClipCompressor::heard)
                .map(Box::new),
            noise_reduction: audio
                .noise_reduction
                .filter(crate::model::NoiseReduction::heard)
                .map(Box::new),
            reverb: audio
                .reverb
                .filter(crate::model::Reverb::heard)
                .map(Box::new),
            plugins: audio
                .plugins
                .iter()
                .filter(|x| x.heard())
                .cloned()
                .collect(),
        }
    }
}
