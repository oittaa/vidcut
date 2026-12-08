use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::effect_keys::Keyed as _;
use crate::error::{Error, Result};
use crate::generators::{Axis, Pattern};
use crate::model::{
    AlphaMode, BusSend, Chart, Clip, ClipCache, ClipRetime, ClipScaling, ColorSpace, CompositeMode,
    Compound, DuckDetect, Generator, Grade, GradeWindow, Gradient, Hdr, Keyframe, MatteTiming,
    Media, MediaUpscale, Node, PathFollow, Picture, PictureTransition, Project, PushPreset,
    ResizeFilter, Retime, Section, Settings, SlidePreset, SmoothMode, TimelineColors,
    TimelineSpace, Title, Tool, Track, TrackFormat, TrackKind, Transition, Upscale, VcaLevel,
    WindowTrack,
};
use crate::motion::{FollowPose, FollowedPath};
use crate::otio::transitions;
use crate::shared::{Shared, SharedVec};
use crate::time::Rational;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderPlan {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u16,
    /// Output length in frames.
    pub frames: i64,
    pub video: Vec<VideoPiece>,
    /// Audio lanes to mix; each covers all of [`samples`](Self::samples).
    pub audio: Vec<Vec<AudioPiece>>,
    /// The ducking of audio lanes (decision D76).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ducking: Vec<Ducking>,
    /// The mix of each track with sound, before the plan's mix. Left out
    /// when the plan has no sound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strips: Vec<Strip>,
    /// The buses of the timeline, `B1` first, also when no track has sound.
    /// The strips go to them, and the plan's sound is the sound of one of
    /// them. Left out for the sound of one source, where the strips go to
    /// the plan's mix, and for a picture alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<BusMix>,
    /// The bus that the plan's sound is, as an index of `buses`: the
    /// first, or the one that an export names. Left out at 0.
    #[serde(default, skip_serializing_if = "is_first")]
    pub bus: usize,
    /// Timeline range this plan renders, `[start, end)`.
    pub range: (i64, i64),
    /// The frames before the range that the sound of the plan also covers:
    /// the track inserts hear them, and an export leaves them out. Left out
    /// at 0.
    #[serde(default, skip_serializing_if = "no_lead")]
    pub lead: i64,
    /// A name for the output (per-clip exports: the clip's name).
    pub name: String,
    /// The timeline color space, resolved. Every mix happens in it
    /// (decision D50). Left out in SDR.
    #[serde(default, skip_serializing_if = "TimelineSpace::is_sdr")]
    pub colors: TimelineSpace,
    /// The output color space of exports, when it differs from the timeline.
    /// Left out when exports follow the timeline color space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_colors: Option<TimelineSpace>,
    /// The resize filter for scaled pictures on this timeline; left out at
    /// `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the whole frame goes
    /// through after its subtitles, before the output's colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_lut: Option<PathBuf>,
    /// The timeline grade: a tree of correctors and mixers on the whole
    /// frame after the tracks mix, before its subtitles. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_grade: Option<Grade>,
    /// Each field of an interlaced source is a frame of its own: an
    /// interlaced picture shows its second field in the later half of its
    /// frame. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fields: bool,
}

pub fn timeline_colors(p: &Project) -> TimelineSpace {
    match p.timeline_colors() {
        TimelineColors::Sdr => TimelineSpace::Sdr,
        TimelineColors::P3D65 => TimelineSpace::P3D65,
        TimelineColors::P3D65Gamma24 => TimelineSpace::P3D65Gamma24,
        TimelineColors::P3Dci => TimelineSpace::P3Dci,
        TimelineColors::P3D60 => TimelineSpace::P3D60,
        TimelineColors::Rec2020 => TimelineSpace::Rec2020,
        TimelineColors::Pq => TimelineSpace::Pq,
        TimelineColors::Hlg => TimelineSpace::Hlg,
        TimelineColors::DaVinciWideGamut => TimelineSpace::DaVinciWideGamut,
        TimelineColors::Auto => auto_colors(p),
    }
}

pub fn output_colors(p: &Project) -> Option<TimelineSpace> {
    p.output_colors().space()
}

fn may_be_hdr(p: &Project) -> bool {
    p.media.iter().any(|m| {
        if m.color_space.is_tagged() {
            m.info
                .video
                .as_ref()
                .is_some_and(|v| v.hdr.is_some() || v.raw.is_some())
        } else {
            m.color_space.hdr().is_some()
        }
    })
}

pub fn auto_colors(p: &Project) -> TimelineSpace {
    let end = p.end();
    if end <= 0 || !may_be_hdr(p) {
        return TimelineSpace::Sdr;
    }
    let Ok(video) = video_span(p, 0, end) else {
        return TimelineSpace::Sdr;
    };
    colors_in(p, &video)
}

fn colors_in(p: &Project, video: &[VideoPiece]) -> TimelineSpace {
    let pool = p.pool();
    let share = crate::export::color::picture_share(video, |piece| {
        let hdr = match piece {
            VideoPiece::Source {
                media,
                color_space,
                camera_raw,
                ..
            } if color_space.is_tagged() => {
                camera_raw.as_ref().and_then(|r| r.hdr()).or_else(|| {
                    pool.get(media.as_str())
                        .and_then(|m| m.info.video.as_ref())
                        .and_then(|v| v.hdr)
                })
            }
            VideoPiece::Source { color_space, .. } => color_space.hdr(),
            _ => None,
        };
        crate::export::color::PictureKind { hdr, depth: 0 }
    });
    TimelineSpace::from_hdr(share.mostly_hdr().then(|| share.transfer()))
}

/// The mix of a track: its own lanes and the strips of the tracks inside its
/// compound clips. The mix goes through the track's Dialogue Leveler, its
/// inserts, its Dynamics, its equalizer, its pan and its fader, in that
/// order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Strip {
    /// The track that this strip belongs to, as `A1`. Left out for compound
    /// strips and sidechains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// The lanes of the plan's `audio` that it mixes: its track's own.
    pub lanes: Vec<usize>,
    /// The earlier strip that it is mixed into: that of the track that holds
    /// it in a compound clip. Left out for a track of the timeline, which
    /// goes to its `outputs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into: Option<usize>,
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
    /// The sound that its Compressor reads, the Sidechain: the source track
    /// with the tracks of its compound clips. Left out without a Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SidechainMix>,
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
    /// of its track. Left out for a strip that goes `into` another, and in
    /// a mix with no buses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<usize>,
    /// The Bus Sends of its track that are heard. Left out when there are
    /// none, for a strip that goes `into` another, and in a mix with no
    /// buses.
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
    /// Automatic Delay Compensation for this strip's inserts. Usual: on.
    #[serde(default = "strip_adc_on", skip_serializing_if = "is_strip_adc_on")]
    pub adc: bool,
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
    /// Its pan into its `outputs` of two channels or more, from -100 to
    /// 100, by the pan law of a track of its `format`. Left out at 0.
    #[serde(default, skip_serializing_if = "is_centered")]
    pub pan: f64,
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
    pub key: Option<SidechainMix>,
    /// The bus that its Compressor reads, as an index of the plan's `buses`.
    /// Left out without a bus Sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_bus: Option<usize>,
}

fn is_first(bus: &usize) -> bool {
    *bus == 0
}

fn no_lead(lead: &i64) -> bool {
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

/// The source of a Sidechain, as a mix of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SidechainMix {
    /// The lanes of the source track and of the tracks of its compound
    /// clips, after the volume of their clips.
    pub audio: Vec<Vec<AudioPiece>>,
    /// The strips of those lanes. The first is that of the source track, with
    /// its leveler, Dynamics and equalizer, and none of its mute, fader or
    /// pan. Its Dynamics read their own sound. The others are those of the
    /// tracks of its compound clips, as in the plan.
    pub strips: Vec<Strip>,
    /// The ducking of the source track, on the lanes above.
    pub ducking: Vec<Ducking>,
}

impl SidechainMix {
    pub fn of_lanes(audio: Vec<Vec<AudioPiece>>) -> Self {
        let lanes = (0..audio.len()).collect();
        Self {
            audio,
            strips: vec![Strip {
                track: None,
                lanes,
                into: None,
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
                adc: true,
            }],
            ducking: Vec::new(),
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
    /// The sound of its sources, where it can reach the plan.
    pub sources: Vec<DuckSource>,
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

/// The sound of a ducking source's clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DuckSource {
    pub media: String,
    pub stream: u32,
    /// Raw timestamp (s) that source position 0 refers to.
    pub origin: f64,
    /// The timeline frames where it sounds, `[start, end)`.
    pub frames: (i64, i64),
    /// The clip's first frame, its source position there, and its pace.
    pub start: i64,
    pub source_in: i64,
    pub pace: Pace,
    /// The clip gain and the track's fader, in dB; with `keys`, the fader
    /// only.
    pub gain_db: f64,
    /// The clip's volume keyframes (decision D81), on top of `gain_db`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Keyframe>,
    /// The frame of the keyframes' axis at `start`: its source frame, or on a
    /// clip with a speed, its frame on the retimed source.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub key: i64,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum VideoPiece {
    Source {
        media: String,
        path: PathBuf,
        /// Raw timestamp (s) of the media's first video frame (`o`).
        origin: f64,
        /// First source position, in project frames from `origin`.
        source_frame: i64,
        /// The part of a project frame from `source_frame` to its exact first
        /// position, from 0 up to 1.
        #[serde(default, skip_serializing_if = "zero_f64")]
        phase: f64,
        /// Frames of its media in one project frame: the media's rate over
        /// the project's. Frame `k` shows the media frame that plays at its
        /// exact position.
        #[serde(default = "Rational::one", skip_serializing_if = "Rational::is_one")]
        per_frame: Rational,
        frames: i64,
        /// Pictures that aren't a video file's frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<Image>,
        /// How it walks its source: frame `k` shows [`VideoPiece::position`].
        #[serde(default, skip_serializing_if = "Pace::is_normal")]
        pace: Pace,
        /// How its pictures' colors are read: the media's `color_space`.
        #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
        color_space: ColorSpace,
        /// How its pictures' alpha channel is read: the media's `alpha_mode`.
        #[serde(default, skip_serializing_if = "AlphaMode::is_straight")]
        alpha_mode: AlphaMode,
        /// How its pictures are enlarged: the media's `upscale`, with
        /// the upscaler that its setting gives on this computer.
        #[serde(default, skip_serializing_if = "Upscale::is_off")]
        upscale: Upscale,
        /// How it makes a frame between two source frames: its clip's
        /// `retime`, or the project's, as it runs on this computer. Nearest
        /// when each frame lands on a source frame.
        #[serde(default, skip_serializing_if = "Retime::is_nearest")]
        retime: Retime,
        /// Where its picture goes over the frame: its clip's picture, then
        /// that of each compound clip it plays inside, outward. Empty, it
        /// covers the whole frame, its bars black.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its clip's Render Cache.
        #[serde(default, skip_serializing_if = "ClipCache::is_auto")]
        cache: ClipCache,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
        /// Its frames are made frames of a placed picture, from the render
        /// cache: colors over the whole frame. `placed` gives their edges
        /// and alpha.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<CacheFrames>,
        /// The `.cube`, `.vlt`, `.clf` or `.xml` file that its pictures go
        /// through just after their conversion into the timeline color space:
        /// its media's input LUT, or the project's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_lut: Option<PathBuf>,
        /// Resolved Camera Raw decode settings for a RAW media source. Left
        /// out for non-RAW media.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera_raw: Option<Box<crate::camera_raw::ResolvedCameraRaw>>,
    },
    /// A black frame.
    Black { frames: i64 },
    /// A generator's picture, made at the plan's size.
    Generated {
        frames: i64,
        picture: Generated,
        /// Where its picture goes over the frame, as a source's. Empty, it
        /// covers the whole frame.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
    },
    /// An adjustment clip: processes the composited picture strictly below it.
    Adjustment {
        frames: i64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
    },
    /// A compound clip as one picture of the frame size, for a Smooth Cut.
    /// Frame `k` is frame `skip + k` of its `pieces`. Past their end, their
    /// last frame stays.
    Flat {
        frames: i64,
        pieces: Arc<[VideoPiece]>,
        skip: i64,
        /// The compound clips that it plays inside.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
    },
    /// Pictures over each other: `under`, then each of `over` on top of it,
    /// at its level while a dissolve plays (decision D50), each as long as
    /// the piece. `under` is a source, a generator's picture or black; each
    /// of `over` a source, a generator's picture or black.
    Mix {
        under: Box<VideoPiece>,
        over: Vec<Over>,
    },
}

/// What a [`VideoPiece::Generated`] shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Generated {
    /// One color: `[r, g, b]`, each from 0 to 255.
    SolidColor { color: [u8; 3] },
    /// Four colors from the corners. `frame` is the source frame of the
    /// piece's first frame when the gradient has keyframes, and 0 when not.
    FourColorGradient { gradient: Gradient, frame: i64 },
    /// A picture that a rule draws from the size of the timeline.
    Chart { chart: Chart },
    /// The picture of a clip whose media is out of the pool: Media Offline
    /// on dark red, in a 16:9 box in the middle of a black frame.
    Offline,
    /// A title's text, drawn at the size of the timeline on a clear picture.
    Title(Box<ShownTitle>),
}

impl Generated {
    pub fn of(g: &Generator, frame: i64) -> Option<Self> {
        match g {
            Generator::SolidColor { color } => Some(Self::SolidColor { color: *color }),
            Generator::FourColorGradient(gradient) => Some(Self::FourColorGradient {
                gradient: gradient.clone(),
                frame: if gradient.is_keyed() { frame } else { 0 },
            }),
            other => other.chart().map(|chart| Self::Chart { chart }),
        }
    }

    pub fn is_keyed(&self) -> bool {
        match self {
            Self::FourColorGradient { gradient, .. } => gradient.is_keyed(),
            Self::Title(t) => t.title.is_keyed() || t.title.moves(),
            _ => false,
        }
    }

    pub fn after(&self, k: i64) -> Self {
        match self {
            still if !still.is_keyed() => still.clone(),
            Self::FourColorGradient { gradient, frame } => Self::FourColorGradient {
                gradient: gradient.clone(),
                frame: frame + k,
            },
            Self::Title(t) => Self::Title(Box::new(t.after(k))),
            other => other.clone(),
        }
    }

    pub fn held(&self) -> Self {
        match self {
            Self::FourColorGradient { gradient, frame } if gradient.is_keyed() => {
                let at = |axis| gradient.center_at(axis, *frame as f64);
                Self::FourColorGradient {
                    gradient: Gradient {
                        center_x: at(Axis::X),
                        center_x_keys: Vec::new(),
                        center_y: at(Axis::Y),
                        center_y_keys: Vec::new(),
                        ..gradient.clone()
                    },
                    frame: 0,
                }
            }
            Self::Title(t) if self.is_keyed() => Self::Title(Box::new(ShownTitle {
                run: Run {
                    held: true,
                    ..t.run
                },
                ..(**t).clone()
            })),
            other => other.clone(),
        }
    }

    pub fn at(&self, k: i64) -> Option<Pattern> {
        match self {
            Self::SolidColor { color } => Some(Pattern::SolidColor(*color)),
            Self::FourColorGradient { gradient, frame } => {
                Some(Pattern::of_gradient(gradient, (frame + k) as f64))
            }
            Self::Chart { chart } => Some(Pattern::Chart(*chart)),
            Self::Offline => Some(Pattern::Offline),
            Self::Title(_) => None,
        }
    }
}

/// The text of a title clip, with where the piece is in its clip. `run`
/// and `source_in` are 0 when the text has no keyframes and does not move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShownTitle {
    pub title: Title,
    pub run: Run,
    /// The source frame of its clip's first frame, which its keyframes are
    /// counted from.
    pub source_in: i64,
}

/// Where a piece is in its clip, which a moving title and a Dynamic Zoom
/// are placed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Frames of the clip before the piece's first.
    pub at: i64,
    /// The clip's length in frames, negative where it plays backward.
    pub of: i64,
    /// The clip stays on its frame `at`, as in a frozen compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

impl Run {
    pub fn after(&self, k: i64) -> Self {
        Self {
            at: if self.held { self.at } else { self.at + k },
            ..*self
        }
    }

    pub fn top(&self, k: i64, picture: f64, (lift, travel): (f64, f64)) -> f64 {
        let t = ((self.at + k) as f64 + 1.0) / self.of.max(1) as f64;
        picture + lift - t * travel
    }

    pub fn share(&self) -> f64 {
        if self.of == 0 {
            0.0
        } else {
            self.at as f64 / self.of as f64
        }
    }
}

impl ShownTitle {
    pub fn after(&self, k: i64) -> Self {
        Self {
            title: self.title.clone(),
            run: self.run.after(k),
            source_in: self.source_in,
        }
    }

    pub fn frame(&self) -> f64 {
        (self.source_in + self.run.at) as f64
    }

    pub fn sampled(self) -> Self {
        Self {
            title: self.title.sampled(self.frame()),
            ..self
        }
    }
}

/// A picture over the others of a [`VideoPiece::Mix`]: at the level its
/// ramp gives each frame, or placed over the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Over {
    pub piece: VideoPiece,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// The incoming side of a Smooth Cut. Each frame is made from the
    /// picture before it and this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<Smooth>,
}

/// How a Smooth Cut makes each frame from its two pictures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Smooth {
    /// The process that makes a frame between the two pictures.
    pub retime: Retime,
    /// How far the frame is from the outgoing picture to the incoming one,
    /// from 0 to 1, at frames from the start of the transition.
    pub keys: Vec<Keyframe>,
    /// The composite mode of the outgoing clip. It mixes the made frame with
    /// the layers below. Left out, the made frame covers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CompositeMode>,
    /// A side is a picture with alpha. The layers below show through the
    /// made frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
}

impl Smooth {
    fn of(p: &Project, d: &transitions::Playing) -> Option<(Self, SmoothMode)> {
        let (kind, keys) = transitions::course_played(d.transition, d.frames.1 - d.frames.0)?;
        let PictureTransition::SmoothCut { mode, process, .. } = kind else {
            return None;
        };
        let retime = process.retime();
        let composite = d
            .before
            .map(|c| mode_at(p, c, c.end() - 1))
            .filter(|m| *m != CompositeMode::Normal && !m.is_matte());
        let smooth = Self {
            retime,
            keys,
            mode: composite,
            clear: false,
        };
        Some((smooth, mode))
    }

    pub fn lay(&self, placed: &mut Vec<Placed>) {
        if let Some(own) = placed.first_mut() {
            own.picture.composite_mode = self.mode.or(own.picture.composite_mode);
            return;
        }
        placed.extend((self.mode.is_some() || self.clear).then(|| Placed {
            clip: String::new(),
            picture: Picture {
                composite_mode: self.mode,
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }));
    }

    pub fn at(&self, ramp: &Ramp, k: i64) -> f64 {
        let f = ramp.frame(k) as f64;
        let p = crate::keyframes::value_at(&self.keys, f).unwrap_or(0.0);
        (p + 0.5 / ramp.of.max(1) as f64).min(1.0)
    }
}

/// The size of a picture before it is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Shape {
    /// Width and height, in pixels.
    pub size: (u32, u32),
    /// The shape of its pixels, width to height.
    pub sar: (i32, i32),
    /// Clockwise degrees that make it upright.
    pub rotation: u16,
}

/// The made frames of a placed picture in the render cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CacheFrames {
    /// The shape of its media.
    pub shape: Shape,
    /// The frames hold all the effects and the grade of its clip. Else
    /// they hold its effects up to the last checked effect.
    pub whole: bool,
}

/// A clip's picture as it goes over the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placed {
    pub clip: String,
    pub picture: Picture,
    /// How much larger the scaling of its clip makes its picture than the
    /// fit into the frame, `[x, y]` across and down, about the middle of
    /// the frame. Its picture's own `scaling` is left out. Left out at the
    /// fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapped: Option<[f64; 2]>,
    /// Where the piece's first frame is in the clip, for a picture with a
    /// Dynamic Zoom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    /// The keyframe position of this picture: its source frame, or on a
    /// clip with a speed, its frame on the retimed source. Keyed values are
    /// read here. `after` moves it with the piece (decision D75).
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub source: i64,
    /// How many frames this picture is after the clip's first, for an effect
    /// that changes by itself from frame to frame. A cached piece has 0 here
    /// when no effect of its picture does.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub frame: i64,
    /// Timeline start of the clip, until the first `after` places it.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub start: i64,
    /// Set once `after` has placed this picture on a timeline frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ready: bool,
    /// The level or the move of a transition at an edge of this compound
    /// clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// This is no picture. It joins the two sides of a transition at an edge
    /// of a compound clip: they add up, then go over the layers below.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crossing: bool,
    /// The Push or the Slide of this crossing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moving: Option<Move>,
    /// The way from its keyframe position to the frame of its file, for the
    /// keyframes of its composition. Left out on a clip without a speed
    /// whose file has the rate of the timeline.
    #[serde(default, skip_serializing_if = "FileClock::is_plain")]
    pub clock: FileClock,
    /// True when this placement belongs to an adjustment clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// The viewer shows the picture of this node of the grade, with the
    /// Mask Overlay, in place of the output of the grade. The number counts
    /// the nodes of all the node stack layers. Left out for the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<u32>,
    /// The files of the matte nodes of its grade, one for each pool item.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mattes: Vec<MatteFile>,
    /// Resolved motion path followed by this clip's picture or title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<FollowedPath>,
    /// Resolved motion paths followed by `picture.effects[i].mask`, paired
    /// with the effect index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effect_follows: Vec<(usize, FollowedPath)>,
}

/// The file of the matte nodes of a grade that share a pool item and timing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteFile {
    /// The pool item, as the matte nodes name it.
    pub media: String,
    /// Frame timing (`offset`, `loop`, `freeze`) shared by the matte nodes
    /// reading this entry. Left out at its usual value.
    #[serde(default, skip_serializing_if = "MatteTiming::is_usual")]
    pub timing: MatteTiming,
    /// The pictures of the file, with no alpha, each fitted into the frame.
    /// At the rate of the file, frame `k` shows frame `k` of the file.
    pub pieces: Arc<[VideoPiece]>,
    /// The same pictures with the alpha of the file, or alpha 1 for a file
    /// with no alpha. Left out when each matte node of the item has `lum`
    /// on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<Arc<[VideoPiece]>>,
    /// The rate of the file.
    pub rate: Rational,
    /// The frames of the file.
    pub frames: i64,
}

impl MatteFile {
    pub fn of(p: &Project, m: &Media, timing: MatteTiming, alpha: bool) -> Option<Self> {
        if m.removed || m.info.video.is_none() {
            return None;
        }
        let s = p.flat_settings();
        let frames = p.whole_clip_frames(m).max(1);
        let (path, origin) = origin_of(m);
        let piece = |alpha_mode| -> Arc<[VideoPiece]> {
            Arc::from(vec![VideoPiece::Source {
                media: m.id.clone(),
                path: path.clone(),
                origin,
                source_frame: 0,
                phase: 0.0,
                per_frame: Rational::one(),
                frames,
                image: image_of(m),
                pace: Pace::default(),
                color_space: m.color_space,
                alpha_mode,
                upscale: Upscale::default(),
                retime: Retime::Nearest,
                placed: Vec::new(),
                cache: ClipCache::Auto,
                excluded: false,
                made: None,
                input_lut: m.input_lut.clone().or_else(|| s.input_lut.clone()),
                camera_raw: raw_for(&s.camera_raw, None, m),
            }])
        };
        let mode = match crate::ops::grade_mattes::has_alpha(m) {
            true => m.alpha_mode,
            false => AlphaMode::None,
        };
        Some(Self {
            media: m.id.clone(),
            timing,
            pieces: piece(AlphaMode::None),
            alpha: alpha.then(|| piece(mode)),
            rate: m.rate(p.settings.fps),
            frames,
        })
    }

    pub fn frame_at(&self, source: i64) -> Option<i64> {
        self.timing.frame_at(source, self.frames)
    }
}

pub fn mattes_of(p: &Project, g: Option<&Grade>) -> Vec<MatteFile> {
    let Some(g) = g else {
        return Vec::new();
    };
    let mut ids: Vec<(&str, MatteTiming, bool)> = (g.every_node())
        .filter_map(|d| d.tool.matte())
        .map(|m| (m.media.as_str(), m.timing, !m.lum))
        .collect();
    ids.sort_unstable();
    ids.dedup_by(|b, a| match a.0 == b.0 && a.1 == b.1 {
        true => {
            a.2 |= b.2;
            true
        }
        false => false,
    });
    (ids.into_iter())
        .filter_map(|(id, timing, alpha)| MatteFile::of(p, p.media(id)?, timing, alpha))
        .collect()
}

pub fn resolve_follow(
    p: &Project,
    follow: &PathFollow,
    span: (i64, i64),
    default_ref: i64,
    hold: bool,
) -> Option<FollowedPath> {
    let mut visited = HashSet::new();
    resolve_follow_inner(p, follow, span, default_ref, hold, &mut visited)
}

fn resolve_follow_inner(
    p: &Project,
    follow: &PathFollow,
    span: (i64, i64),
    default_ref: i64,
    hold: bool,
    visited: &mut HashSet<String>,
) -> Option<FollowedPath> {
    if !follow.active() || span.1 <= span.0 || !visited.insert(follow.clip.clone()) {
        return None;
    }
    let out = (|| {
        let s = p.clip(&follow.clip)?;
        let pattern = (s
            .picture
            .as_ref()?
            .composition
            .as_ref()?
            .node(&follow.node)?)
        .tool
        .tracker()?
        .patterns
        .get((follow.pattern as usize).checked_sub(1)?)?;
        let path_holds = pattern.path.as_ref().is_none_or(|m| m.tracked);
        let effective_hold = hold || path_holds;
        let clock = FileClock::of(p, s);
        let (pw, ph) = (p.width().max(1), p.height().max(1));
        let (fw, fh) = (f64::from(pw), f64::from(ph));
        let (fitted, pixels, mapped) = clip_geometry(p, s);
        let src_aspect = if pixels.1 > 0.0 {
            pixels.0 / pixels.1
        } else {
            1.0
        };
        let s_follow = s
            .picture
            .as_ref()
            .and_then(|x| x.follow.as_ref())
            .filter(|f| f.active())
            .and_then(|f| resolve_follow_inner(p, f, (s.start, s.end()), s.start, true, visited));
        let bare = bare_picture(s);
        let pose_at = |t: i64, force_hold: bool| -> Option<FollowPose> {
            if !force_hold && (t < s.start || t >= s.end()) {
                return None;
            }
            let ts = t.clamp(s.start, (s.end() - 1).max(s.start));
            let file_frame = clock.frame(s.content_at(ts)) as f64;
            let area = match (&pattern.path, force_hold) {
                (Some(m), true) => m.held_at(file_frame)?,
                (Some(m), false) => m.base_at(file_frame)?,
                (None, _) => pattern.own(),
            };
            let shift = pattern.shift();
            let uv = [area.center[0] + shift[0], area.center[1] - shift[1]];
            let run = Run {
                at: ts - s.start,
                of: s.duration,
                held: false,
            };
            let mut s_placed = Placed::at(s, bare.clone(), run, ts);
            s_placed.mapped = mapped;
            s_placed.clock = clock.clone();
            s_placed.follow = s_follow.clone();
            let s_level = crate::place::Placing::new(&[s_placed], (fw, fh), fitted, pixels).level;
            let c_px = crate::place::ahead(&s_level.back, uv);
            if !c_px[0].is_finite() || !c_px[1].is_finite() {
                return None;
            }
            let (sin, cos) = area.rotation.to_radians().sin_cos();
            let sx = if area.size[0] > 1e-6 {
                area.size[0]
            } else {
                0.05
            };
            let sy = if area.size[1] > 1e-6 {
                area.size[1]
            } else {
                0.05
            };
            let uv_x = [uv[0] + 0.5 * sx * cos, uv[1] - 0.5 * sx * sin * src_aspect];
            let uv_y = [uv[0] + 0.5 * sy * sin / src_aspect, uv[1] + 0.5 * sy * cos];
            let px_x = crate::place::ahead(&s_level.back, uv_x);
            let px_y = crate::place::ahead(&s_level.back, uv_y);
            let vx = [px_x[0] - c_px[0], px_x[1] - c_px[1]];
            let vy = [px_y[0] - c_px[0], px_y[1] - c_px[1]];
            let wx = if area.size[0] > 1e-6 && vx[0].is_finite() && vx[1].is_finite() {
                2.0 * vx[0].hypot(vx[1]) / fw
            } else {
                0.0
            };
            let hy = if area.size[1] > 1e-6 && vy[0].is_finite() && vy[1].is_finite() {
                2.0 * vy[0].hypot(vy[1]) / fh
            } else {
                0.0
            };
            let rotation = if vx[0].is_finite() && vx[1].is_finite() && vx[0].hypot(vx[1]) > 1e-9 {
                (-vx[1]).atan2(vx[0]).to_degrees()
            } else {
                area.rotation
            };
            Some(FollowPose {
                center: [c_px[0] / fw, c_px[1] / fh],
                size: [wx, hy],
                rotation,
            })
        };
        let ref_frame = follow.reference.unwrap_or(default_ref);
        let reference = pose_at(ref_frame, true)?;
        let cap = crate::ops::grade_windows::MATRICES_KEPT as i64;
        let end = span.0 + (span.1 - span.0).min(cap);
        let poses: Vec<Option<FollowPose>> =
            (span.0..end).map(|t| pose_at(t, effective_hold)).collect();
        if poses.iter().all(Option::is_none) {
            return None;
        }
        Some(FollowedPath {
            first: span.0,
            reference,
            poses: Arc::new(poses),
            hold: effective_hold,
            position: follow.position,
            scale: follow.scale,
            rotation: follow.rotation,
            relative: follow.relative,
            offset: follow.offset,
        })
    })();
    visited.remove(&follow.clip);
    out
}

fn clip_geometry(p: &Project, c: &Clip) -> ([f64; 4], (f64, f64), Option<[f64; 2]>) {
    let (pw, ph) = (p.width().max(1), p.height().max(1));
    let (fw, fh) = (f64::from(pw), f64::from(ph));
    match p
        .media(&c.media)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
    {
        Some(v) => {
            let size = (v.width, v.height);
            let sar = (v.sar[0], v.sar[1]);
            let fitted = crate::place::fitted(size, sar, v.rotation, (pw, ph));
            let pixels = match v.rotation % 180 == 90 {
                true => (f64::from(v.height), f64::from(v.width)),
                false => (f64::from(v.width), f64::from(v.height)),
            };
            let own = c
                .picture
                .as_ref()
                .map_or(ClipScaling::Project, |x| x.scaling);
            let mapped = crate::place::map_of(v, own.or(p.scaling()), (pw, ph));
            (fitted, pixels, mapped)
        }
        None => ([0.0, 0.0, fw, fh], (fw, fh), None),
    }
}

fn bare_picture(c: &Clip) -> Picture {
    c.picture
        .as_deref()
        .cloned()
        .map(|mut pic| {
            pic.effects.clear();
            pic.composition = None;
            pic.grade = None;
            pic.pre_clip_grade = None;
            pic
        })
        .unwrap_or_default()
}

fn clip_window_back(
    p: &Project,
    c: &Clip,
    follow: Option<&FollowedPath>,
    at: i64,
    (fw, fh): (f64, f64),
) -> [f64; 8] {
    let (fitted, pixels, mapped) = clip_geometry(p, c);
    let ts = at.clamp(c.start, (c.end() - 1).max(c.start));
    let run = Run {
        at: ts - c.start,
        of: c.duration,
        held: false,
    };
    let mut placed = Placed::at(c, bare_picture(c), run, ts);
    placed.mapped = mapped;
    placed.clock = FileClock::of(p, c);
    placed.follow = follow.cloned();
    let mapped_fit = placed.mapped_rect(fitted, (fw, fh));
    let level = crate::place::Placing::new(&[placed], (fw, fh), fitted, pixels).level;
    crate::place::window_back(&level.back, mapped_fit, (fw, fh))
}

fn jacobian_2x2(wb: &[f64; 8], at: [f64; 2], (fw, fh): (f64, f64)) -> Option<[f64; 4]> {
    let to_win = |px: [f64; 2]| {
        let uv = crate::place::apply(wb, px);
        [uv[0] * fw, uv[1] * fh]
    };
    let step = 0.05 * fw.min(fh).max(1.0);
    let o = to_win(at);
    let x = to_win([at[0] + step, at[1]]);
    let y = to_win([at[0], at[1] + step]);
    let j = [
        (x[0] - o[0]) / step,
        (y[0] - o[0]) / step,
        (x[1] - o[1]) / step,
        (y[1] - o[1]) / step,
    ];
    j.iter().all(|v| v.is_finite()).then_some(j)
}

fn mat2_mul([a0, b0, c0, d0]: [f64; 4], [a1, b1, c1, d1]: [f64; 4]) -> [f64; 4] {
    [
        a0 * a1 + b0 * c1,
        a0 * b1 + b0 * d1,
        c0 * a1 + d0 * c1,
        c0 * b1 + d0 * d1,
    ]
}

fn mat2_inv([a, b, c, d]: [f64; 4]) -> Option<[f64; 4]> {
    let det = a * d - b * c;
    (det.is_finite() && det.abs() > 1e-12).then_some([d / det, -b / det, -c / det, a / det])
}

struct WindowRef {
    wb: [f64; 8],
    jr_inv: Option<[f64; 4]>,
}

fn window_ref(
    p: &Project,
    fp: &FollowedPath,
    (c, c_follow): (&Clip, Option<&FollowedPath>),
    ref_t: i64,
    (fw, fh): (f64, f64),
) -> WindowRef {
    let ref_follow = match c_follow {
        Some(cf) if ref_t >= cf.first && ref_t < cf.first + cf.poses.len() as i64 => None,
        _ => follow_for(
            p,
            c,
            c.picture.as_ref().and_then(|pic| pic.follow.as_ref()),
            ref_t,
        ),
    };
    let wb = clip_window_back(p, c, ref_follow.as_ref().or(c_follow), ref_t, (fw, fh));
    let ref_px = [fp.reference.center[0] * fw, fp.reference.center[1] * fh];
    let jr_inv = jacobian_2x2(&wb, ref_px, (fw, fh)).and_then(mat2_inv);
    WindowRef { wb, jr_inv }
}

fn follow_matrix_in_window(
    p: &Project,
    fp: &FollowedPath,
    target: Option<(&Clip, Option<&FollowedPath>, &WindowRef)>,
    pinned_from: [f64; 2],
    (at, ref_t): (i64, i64),
    (fw, fh): (f64, f64),
) -> Option<[f64; 9]> {
    let m = fp.forward_from(at, (fw, fh), pinned_from)?;
    let Some((c, c_follow, wref)) = target else {
        return Some(crate::window_key::on_middle(&m, [fw, fh]));
    };
    let (from_px, to_px, s, deg) = fp.params(at, (fw, fh), pinned_from)?;
    let wb_t = match at == ref_t {
        true => wref.wb,
        false => clip_window_back(p, c, c_follow, at, (fw, fh)),
    };
    let to_win = |wb: &[f64; 8], px: [f64; 2]| {
        let uv = crate::place::apply(wb, px);
        [uv[0] * fw, uv[1] * fh]
    };
    let from_w = match fp.relative {
        true => to_win(&wref.wb, from_px),
        false => pinned_from,
    };
    let to_w = to_win(&wb_t, to_px);
    if !from_w[0].is_finite()
        || !from_w[1].is_finite()
        || !to_w[0].is_finite()
        || !to_w[1].is_finite()
    {
        return Some(crate::window_key::on_middle(&m, [fw, fh]));
    }
    let (sin, cos) = deg.to_radians().sin_cos();
    let lin = [s * cos, s * sin, -s * sin, s * cos];
    let [a, b, c0, d] = match (jacobian_2x2(&wb_t, to_px, (fw, fh)), wref.jr_inv) {
        (Some(jt), Some(jr_inv)) => mat2_mul(mat2_mul(jt, lin), jr_inv),
        _ => lin,
    };
    let e = to_w[0] - a * from_w[0] - b * from_w[1];
    let f = to_w[1] - c0 * from_w[0] - d * from_w[1];
    let mat = [a, b, e, c0, d, f, 0.0, 0.0, 1.0];
    Some(crate::window_key::on_middle(&mat, [fw, fh]))
}

pub fn follow_for(
    p: &Project,
    c: &Clip,
    follow: Option<&PathFollow>,
    at: i64,
) -> Option<FollowedPath> {
    let follow = follow.filter(|f| f.active())?;
    let mut visited = HashSet::from([c.id.clone()]);
    resolve_follow_inner(p, follow, (at, at + 1), c.start, true, &mut visited)
}

pub fn window_follow_matrix(
    p: &Project,
    clip: Option<&Clip>,
    w: &GradeWindow,
    at: i64,
) -> Option<[f64; 9]> {
    let follow = w.follow.as_ref().filter(|f| f.active())?;
    let default_ref = clip
        .map(|c| c.start)
        .or_else(|| p.clip(&follow.clip).map(|c| c.start))
        .unwrap_or(at);
    let ref_t = follow.reference.unwrap_or(default_ref);
    let fp = resolve_follow(p, follow, (at, at + 1), default_ref, true)?;
    let frame = (f64::from(p.width().max(1)), f64::from(p.height().max(1)));
    let pinned_from = crate::window_key::shaped(w, [frame.0, frame.1]).middle;
    let c_follow = clip.and_then(|c| {
        follow_for(
            p,
            c,
            c.picture.as_ref().and_then(|pic| pic.follow.as_ref()),
            at,
        )
    });
    let wref = clip.map(|c| window_ref(p, &fp, (c, c_follow.as_ref()), ref_t, frame));
    let target = clip
        .zip(wref.as_ref())
        .map(|(c, r)| (c, c_follow.as_ref(), r));
    follow_matrix_in_window(p, &fp, target, pinned_from, (at, ref_t), frame)
}

pub fn resolve_grade_follows(
    p: &Project,
    grade: &mut Grade,
    span: (i64, i64),
    key_first: i64,
    target: Option<(&Clip, Option<&FollowedPath>)>,
) {
    if span.1 <= span.0 {
        return;
    }
    let frame = (f64::from(p.width().max(1)), f64::from(p.height().max(1)));
    let cap = crate::ops::grade_windows::MATRICES_KEPT as i64;
    let end = span.0 + (span.1 - span.0).min(cap);
    let default_ref = target.map(|(c, _)| c.start);
    grade.visit_nodes_mut(&mut |d| {
        for w in &mut d.windows {
            let Some(follow) = w.follow.as_ref().filter(|f| f.active()) else {
                continue;
            };
            let ref_default = default_ref
                .or_else(|| p.clip(&follow.clip).map(|c| c.start))
                .unwrap_or(span.0);
            let ref_t = follow.reference.unwrap_or(ref_default);
            let Some(fp) = resolve_follow(p, follow, (span.0, end), ref_default, true) else {
                continue;
            };
            let pinned_from = crate::window_key::shaped(w, [frame.0, frame.1]).middle;
            let wref = target.map(|t| window_ref(p, &fp, t, ref_t, frame));
            let win_target = target.zip(wref.as_ref()).map(|((c, cf), r)| (c, cf, r));
            let matrices: Vec<Option<[f64; 9]>> = (span.0..end)
                .map(|t| {
                    follow_matrix_in_window(p, &fp, win_target, pinned_from, (t, ref_t), frame)
                })
                .collect();
            if matrices.iter().any(Option::is_some) {
                w.track = Some(WindowTrack {
                    first: key_first,
                    matrices: Arc::new(matrices),
                });
            }
        }
    });
}

pub fn attach_follows(p: &Project, c: &Clip, own: &mut Placed, span: (i64, i64)) {
    if span.1 <= span.0 {
        return;
    }
    if let Some(follow) = own.picture.follow.as_ref().filter(|f| f.active()) {
        let mut visited = HashSet::from([c.id.clone()]);
        own.follow = resolve_follow_inner(p, follow, span, c.start, true, &mut visited);
    }
    own.effect_follows.clear();
    for (i, e) in own.picture.effects.iter().enumerate() {
        let Some(follow) = e
            .mask
            .as_ref()
            .filter(|m| m.on)
            .and_then(|m| m.follow.as_ref())
            .filter(|f| f.active())
        else {
            continue;
        };
        if let Some(fp) = resolve_follow(p, follow, span, c.start, false) {
            own.effect_follows.push((i, fp));
        }
    }
    let key_first = c.content_at(span.0);
    let target = Some((c, own.follow.as_ref()));
    if let Some(g) = own.picture.grade.as_mut() {
        resolve_grade_follows(p, g, span, key_first, target);
    }
    if let Some(g) = own.picture.pre_clip_grade.as_mut() {
        resolve_grade_follows(p, g, span, key_first, target);
    }
}

fn zero_i64(n: &i64) -> bool {
    *n == 0
}

fn unscaled(picture: Picture) -> Picture {
    Picture {
        scaling: ClipScaling::Project,
        ..picture
    }
}

/// The way from a keyframe position of a clip to the frame of its file that
/// the clip shows there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileClock {
    /// How the clip walks its source from its first frame.
    pub pace: Pace,
    /// The source frame of the clip's first frame.
    pub from: i64,
    /// The clip's `phase`.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub phase: f64,
    /// The keyframe position of the clip's first frame.
    pub key: i64,
    /// The frame rate of the timeline and the frame rate of the file, when
    /// they are not the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rates: Option<[Rational; 2]>,
}

impl FileClock {
    pub fn of(p: &Project, c: &Clip) -> Self {
        let fps = p.fps();
        let file = p
            .media(&c.media)
            .map(|m| m.rate(p.settings.fps))
            .filter(|f| f.num() > 0 && *f != fps);
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_at(c.start),
            rates: file.map(|f| [fps, f]),
        }
    }

    pub fn plain(c: &Clip) -> Self {
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_at(c.start),
            rates: None,
        }
    }

    pub fn is_plain(&self) -> bool {
        self.rates.is_none()
            && self.pace == Pace::default()
            && self.from == self.key
            && self.phase == 0.0
    }

    pub fn rate(&self, fps: f64) -> f64 {
        self.rates.map_or(fps, |[_, file]| file.as_f64())
    }

    pub fn source(&self, key: i64) -> i64 {
        self.from + self.pace.offset(key - self.key)
    }

    pub fn file(&self, source: i64) -> i64 {
        self.shown(source as f64)
    }

    fn shown(&self, source: f64) -> i64 {
        match self.rates {
            None => source_frame(source),
            Some([fps, file]) => shown_frame(file.over(fps), source),
        }
    }

    pub fn file_end(&self, end: i64) -> i64 {
        match self.rates {
            None => end,
            Some([fps, file]) => (end as f64 * file.over(fps).as_f64() - 1e-6).ceil() as i64,
        }
    }

    pub fn source_of(&self, file: f64) -> f64 {
        match self.rates {
            None => file,
            Some([fps, rate]) => file * fps.over(rate).as_f64(),
        }
    }

    pub fn frame(&self, key: i64) -> i64 {
        self.shown(self.from as f64 + self.phase + self.pace.exact(key - self.key))
    }
}

impl Placed {
    pub fn of(clip: &Clip, picture: Picture, run: Run) -> Self {
        let picture = unscaled(crate::ops::picture::working(picture));
        Self {
            clip: clip.id.clone(),
            run: picture.dynamic_zoom.map(|_| run),
            picture,
            mapped: None,
            source: clip.content_at(clip.start),
            frame: 0,
            start: clip.start,
            ready: false,
            ramp: None,
            crossing: false,
            moving: None,
            clock: FileClock::default(),
            adjustment: clip.adjustment,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }
    }

    pub fn at(clip: &Clip, picture: Picture, run: Run, time: i64) -> Self {
        let picture = unscaled(crate::ops::picture::working(picture));
        let run = picture.dynamic_zoom.map(|_| run);
        Self {
            clip: clip.id.clone(),
            picture,
            mapped: None,
            run,
            source: clip.content_at(time),
            frame: time - clip.start,
            start: clip.start,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: FileClock::default(),
            adjustment: clip.adjustment,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }
    }

    pub fn timeline_frame(&self) -> i64 {
        self.start + self.frame
    }

    pub fn follow_back(&self, frame: (f64, f64)) -> Option<[f64; 8]> {
        self.follow
            .as_ref()?
            .back_matrix(self.timeline_frame(), frame)
    }

    pub fn follow_scale_turn(&self) -> (f64, f64) {
        let Some(f) = &self.follow else {
            return (1.0, 0.0);
        };
        let t = self.timeline_frame();
        (f.scale_at(t), f.rotation_at(t))
    }

    pub fn effect_follow(&self, i: usize) -> Option<&FollowedPath> {
        self.effect_follows
            .iter()
            .find(|(k, _)| *k == i)
            .map(|(_, f)| f)
    }

    pub fn follows(&self) -> bool {
        let comp = self.picture.composition.as_ref();
        comp.is_some_and(|c| !c.followed().is_empty())
            || self.follow.is_some()
            || !self.effect_follows.is_empty()
    }

    pub fn stamp_at(&self, source: i64) -> u64 {
        use std::hash::{Hash, Hasher};
        let frame = self.clock.frame(source) as f64;
        let mut hasher = std::hash::DefaultHasher::new();
        let comp = self.picture.composition.iter();
        for (tracker, k, m) in comp.flat_map(|c| c.followed()) {
            if let Some(area) = m.base_at(frame) {
                (tracker, k).hash(&mut hasher);
                let numbers = area.center.iter().chain(&area.size).chain([&area.rotation]);
                for v in numbers {
                    v.to_bits().hash(&mut hasher);
                }
            }
        }
        let tl = self.timeline_frame() + (source - self.source);
        if let Some(f) = &self.follow {
            f.hash_at(tl, &mut hasher);
        }
        for (i, f) in &self.effect_follows {
            i.hash(&mut hasher);
            f.hash_at(tl, &mut hasher);
        }
        hasher.finish()
    }

    pub fn hold(&mut self, one: bool) {
        let frame = one.then(|| self.clock.frame(self.source) as f64);
        if let Some(c) = self.picture.composition.as_mut() {
            c.hold(frame);
        }
        let at = self.clock.frame(self.source);
        let made = self.picture.stabilization.as_mut();
        if one && let Some(m) = made.and_then(|s| s.made.as_mut()) {
            m.frames = Arc::new(m.at(at).into_iter().collect());
            m.first = at;
        }
        if one {
            let tl = self.timeline_frame();
            if let Some(f) = self.follow.as_mut() {
                *f = f.held(tl);
            }
            for (_, f) in &mut self.effect_follows {
                *f = f.held(tl);
            }
        }
    }

    pub fn steadied(&self) -> Option<[f64; 8]> {
        let s = self.picture.stabilization.as_ref()?.working()?;
        let back = s.at(self.clock.frame(self.source))?;
        Some(back.map(f64::from))
    }

    fn keeps_cover(&self) -> bool {
        !self.crossing
            && self.ramp.is_none()
            && self.mapped.is_none()
            && self.follow.is_none()
            && self.picture.is_usual()
    }

    pub fn mapped_rect(&self, rect: [f64; 4], frame: (f64, f64)) -> [f64; 4] {
        crate::place::mapped_rect(rect, self.mapped, frame)
    }

    pub fn source_after(&self, k: i64) -> i64 {
        self.source + if self.ready { k } else { k - self.start }
    }

    pub fn after(&self, k: i64) -> Self {
        Self {
            clip: self.clip.clone(),
            picture: self.picture.clone(),
            mapped: self.mapped,
            run: self.run.map(|r| r.after(k)),
            source: self.source_after(k),
            frame: self.frame + if self.ready { k } else { k - self.start },
            start: self.start,
            ready: true,
            ramp: self.ramp.map(|r| r.after(k)),
            crossing: self.crossing,
            moving: self.moving.clone(),
            clock: self.clock.clone(),
            adjustment: self.adjustment,
            overlay: self.overlay,
            mattes: self.mattes.clone(),
            follow: self.follow.clone(),
            effect_follows: self.effect_follows.clone(),
        }
    }

    pub fn zoomed(&self) -> Option<crate::model::ZoomBox> {
        let z = self.picture.dynamic_zoom?;
        Some(z.at(self.run.map_or(0.0, |r| r.share())))
    }

    pub fn for_effects(&self) -> std::borrow::Cow<'_, Self> {
        if !self.adjustment {
            return std::borrow::Cow::Borrowed(self);
        }
        std::borrow::Cow::Owned(Self {
            clip: self.clip.clone(),
            picture: Picture {
                effects: self.picture.effects.clone(),
                grade: self.picture.grade.clone(),
                pre_clip_grade: self.picture.pre_clip_grade.clone(),
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: self.source,
            frame: self.frame,
            start: self.start,
            ready: self.ready,
            ramp: None,
            crossing: false,
            moving: None,
            clock: self.clock.clone(),
            adjustment: self.adjustment,
            overlay: self.overlay,
            mattes: self.mattes.clone(),
            follow: None,
            effect_follows: self.effect_follows.clone(),
        })
    }
}

/// How a dissolve's level goes over its frames (decision D50): straight
/// from 0 to 1, or from 1 to 0 when `falling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Ramp {
    /// Frames of the dissolve before the piece's first.
    pub at: i64,
    /// The dissolve's length in frames.
    pub of: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub falling: bool,
    /// The level stays at frame `at`, as in a frozen compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// A wipe, a Push or a Slide moves this picture, and its level stays 1.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
}

pub const WHOLE: u32 = 1 << 16;

pub const BLACK: [u8; 3] = [0, 0, 0];

impl Ramp {
    pub fn frame(&self, k: i64) -> i64 {
        if self.held { self.at } else { self.at + k }
    }

    pub fn rising(&self, k: i64) -> (i64, i64) {
        (2 * self.frame(k) + 1, 2 * self.of)
    }

    pub fn fraction(&self, k: i64) -> (i64, i64) {
        let rising = self.rising(k);
        if self.falling {
            (rising.1 - rising.0, rising.1)
        } else {
            rising
        }
    }

    pub fn level(&self, k: i64) -> f64 {
        let (n, d) = self.fraction(k);
        n as f64 / d as f64
    }

    pub fn weight(&self, k: i64) -> u32 {
        let (n, d) = self.fraction(k);
        let w = (i128::from(n) * i128::from(WHOLE) * 2 + i128::from(d)) / (2 * i128::from(d));
        w.clamp(0, i128::from(WHOLE)) as u32
    }

    pub fn after(&self, k: i64) -> Self {
        Self {
            at: self.frame(k),
            ..*self
        }
    }
}

/// The way the pictures of a wipe, a Push or a Slide go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Push(PushPreset),
    /// The incoming picture slides in.
    Slide(SlidePreset),
    /// The outgoing picture slides out.
    SlideOut(SlidePreset),
    /// An edge at this angle in degrees crosses the frame. The incoming
    /// picture shows behind it.
    Wipe(i32),
}

/// How a wipe, a Push or a Slide moves its two pictures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Move {
    pub way: Way,
    /// The band on the moving edge: for a Push or a Slide as a part of the
    /// shorter side of the frame, for a wipe as a part of its width.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub border: f64,
    /// The band fades one picture into the other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    pub color: [u8; 3],
    /// The motion blur, from 0 to 1.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub blur: f64,
    /// The progress of the move, from 0 to 1, at frames from the start of
    /// the transition.
    pub keys: Vec<Keyframe>,
}

fn zero_f64(n: &f64) -> bool {
    *n == 0.0
}

impl Move {
    fn of(d: &transitions::Playing) -> Option<Self> {
        let (kind, keys) = transitions::course_played(d.transition, d.frames.1 - d.frames.0)?;
        let (way, motion) = match kind {
            PictureTransition::Wipe { wipe } => (
                Way::Wipe(wipe.angle),
                crate::model::Motion {
                    border: wipe.border,
                    feather: wipe.feather,
                    color: wipe.color,
                    motion_blur: 0.0,
                    course: wipe.course,
                },
            ),
            PictureTransition::Push { preset, motion } => (Way::Push(preset), motion),
            PictureTransition::Slide {
                preset,
                out,
                motion,
            } => match out {
                false => (Way::Slide(preset), motion),
                true => (Way::SlideOut(preset), motion),
            },
            _ => return None,
        };
        Some(Self {
            way,
            border: motion.border.clamp(0.0, crate::model::MAX_BORDER),
            feather: motion.feather,
            color: motion.color,
            blur: motion.motion_blur.clamp(0.0, 1.0),
            keys,
        })
    }

    pub fn at(&self, ramp: &Ramp, k: i64) -> Moving {
        let f = ramp.frame(k) as f64;
        let p = |f: f64| crate::keyframes::value_at(&self.keys, f).unwrap_or(0.0);
        Moving {
            way: self.way,
            progress: p(f),
            step: p(f + 1.0) - p(f),
            border: self.border,
            feather: self.feather,
            color: self.color,
            blur: self.blur,
        }
    }
}

/// A frame of a [`Move`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moving {
    pub way: Way,
    pub progress: f64,
    pub step: f64,
    pub border: f64,
    pub feather: bool,
    pub color: [u8; 3],
    pub blur: f64,
}

/// Where the two pictures of a [`Moving`] are, in pixels of the frame.
/// The upper picture carries the band on the edges that face the lower
/// picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shift {
    pub upper_in: bool,
    pub upper: [f64; 2],
    pub lower: [f64; 2],
    pub picture: [f64; 4],
    pub band: [f64; 4],
    pub facing: [f64; 2],
    pub edge: [f64; 2],
    pub border: f64,
    pub feather: bool,
    pub blur: [f64; 3],
    pub mixes_blur: bool,
    pub still: bool,
    pub wipe: Option<[f64; 3]>,
}

fn push_sign(preset: PushPreset) -> [f64; 2] {
    match preset {
        PushPreset::Left => [1.0, 0.0],
        PushPreset::Right => [-1.0, 0.0],
        PushPreset::Up => [0.0, -1.0],
        PushPreset::Down => [0.0, 1.0],
    }
}

fn slide_sign(preset: SlidePreset) -> [f64; 2] {
    match preset {
        SlidePreset::LeftRight => [1.0, 0.0],
        SlidePreset::RightLeft => [-1.0, 0.0],
        SlidePreset::BottomUp => [0.0, -1.0],
        SlidePreset::TopDown => [0.0, 1.0],
        SlidePreset::TopLeft => [1.0, 1.0],
        SlidePreset::BottomRight => [-1.0, -1.0],
    }
}

impl Moving {
    pub fn shift(&self, (w, h): (u32, u32)) -> Shift {
        let size = [f64::from(w), f64::from(h)];
        let (sign, push, out) = match self.way {
            Way::Push(preset) => (push_sign(preset), true, false),
            Way::Slide(preset) => (slide_sign(preset), false, false),
            Way::SlideOut(preset) => (slide_sign(preset), false, true),
            Way::Wipe(angle) => return self.wiped(angle, size),
        };
        let b = self.border * size[0].min(size[1]);
        let p = self.progress;
        let (mut upper, mut lower, mut facing) = ([0.0; 2], [0.0; 2], [0.0; 2]);
        for a in 0..2 {
            let s = sign[a];
            if s == 0.0 {
                continue;
            }
            let m = p * (size[a] + b);
            facing[a] = if out { -s } else { s };
            upper[a] = if out { s * m } else { s * (m - size[a] - b) };
            lower[a] = if push { s * m } else { 0.0 };
            if self.feather {
                upper[a] += facing[a] * b;
                if push {
                    lower[a] -= facing[a] * b;
                }
            }
        }
        let picture = [upper[0], upper[1], upper[0] + size[0], upper[1] + size[1]];
        let grown = |a: usize, side: f64| match self.feather {
            false if facing[a] == side => b,
            _ => 0.0,
        };
        let band = [
            picture[0] - grown(0, -1.0),
            picture[1] - grown(1, -1.0),
            picture[2] + grown(0, 1.0),
            picture[3] + grown(1, 1.0),
        ];
        let edge = [0, 1].map(|a| match facing[a] > 0.0 {
            true => picture[a + 2],
            false => picture[a],
        });
        let way = [sign[0], if sign[0] == 0.0 { -sign[1] } else { sign[1] }];
        let reach = way[0].hypot(way[1]).max(1.0);
        let forward = |v: [f64; 2]| [0, 1].map(|a| sign[a] * (sign[a] * v[a]).max(0.0));
        let (upper, lower) = match (push, out) {
            (true, _) => (upper, forward(lower)),
            (false, true) => (forward(upper), lower),
            (false, false) => (upper, lower),
        };
        Shift {
            upper_in: !out,
            upper: upper.map(f64::trunc),
            lower: lower.map(f64::trunc),
            picture,
            band,
            facing,
            edge,
            border: b,
            feather: self.feather,
            blur: [
                way[0] / reach,
                way[1] / reach,
                self.blur * 2.0 * size[1] * self.step.abs(),
            ],
            mixes_blur: !push,
            still: self.feather && p <= 0.0,
            wipe: None,
        }
    }

    fn wiped(&self, angle: i32, size: [f64; 2]) -> Shift {
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let way = [sin, -cos];
        let reach = [[0.0, 0.0], [size[0], 0.0], [0.0, size[1]], size]
            .map(|c| c[0] * way[0] + c[1] * way[1]);
        let first = reach.into_iter().fold(f64::INFINITY, f64::min);
        let last = reach.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let b = self.border * size[0];
        let edge = first - b / 2.0 + self.progress * (last - first + b);
        let whole = [0.0, 0.0, size[0], size[1]];
        Shift {
            upper_in: true,
            upper: [0.0; 2],
            lower: [0.0; 2],
            picture: whole,
            band: whole,
            facing: [0.0; 2],
            edge: [0.0; 2],
            border: b,
            feather: self.feather,
            blur: [0.0; 3],
            mixes_blur: false,
            still: false,
            wipe: Some([way[0], way[1], edge]),
        }
    }
}

/// What a source piece shows when it isn't a video file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Image {
    /// One picture (the piece's `path`), for every frame.
    Still,
    /// Numbered pictures.
    Sequence(Box<Numbered>),
}

/// Numbered pictures, one a frame at `rate`: picture `k` is the file
/// `pattern` (a full path, FFmpeg's image2 form) names with the number
/// `first + k`. The piece's `path` is the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Numbered {
    pub pattern: PathBuf,
    pub first: u64,
    pub count: u64,
    pub rate: Rational,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AudioPiece {
    Source {
        media: Box<str>,
        path: Box<PathBuf>,
        /// Which of the media's audio streams.
        stream: u32,
        /// The channels of the stream that its track plays. Left out, all of
        /// them play as the stream's own layout.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heard: Option<Box<Heard>>,
        /// Raw timestamp (s) that source position 0 refers to (`o`).
        origin: f64,
        /// First source sample, counted at the plan's sample rate from `origin`.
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
        /// The fades at the edges of the compound clips around it: their
        /// gains on top of `gain_db`.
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

impl VideoPiece {
    pub fn black(frames: i64) -> Self {
        Self::Black { frames }
    }
    pub fn media_rate(&self, fps: Rational) -> Option<Rational> {
        let Self::Source { per_frame, .. } = self else {
            return None;
        };
        per_frame.times(fps)
    }
    pub fn frames(&self) -> i64 {
        match self {
            Self::Source { frames, .. }
            | Self::Black { frames, .. }
            | Self::Generated { frames, .. }
            | Self::Adjustment { frames, .. }
            | Self::Flat { frames, .. } => *frames,
            Self::Mix { under, .. } => under.frames(),
        }
    }

    pub fn placed(&self) -> &[Placed] {
        match self {
            Self::Source { placed, .. }
            | Self::Generated { placed, .. }
            | Self::Adjustment { placed, .. }
            | Self::Flat { placed, .. } => placed,
            _ => &[],
        }
    }

    pub fn layers(&self) -> Vec<(&VideoPiece, Option<Ramp>)> {
        match self {
            Self::Mix { under, over } => under
                .layers()
                .into_iter()
                .chain(over.iter().map(|o| (&o.piece, o.ramp)))
                .collect(),
            _ => vec![(self, None)],
        }
    }

    pub fn layers_mut(&mut self) -> Vec<&mut VideoPiece> {
        match self {
            Self::Mix { under, over } => under
                .layers_mut()
                .into_iter()
                .chain(over.iter_mut().map(|o| &mut o.piece))
                .collect(),
            _ => vec![self],
        }
    }

    pub fn with_flat_pieces(&self) -> Vec<&VideoPiece> {
        std::iter::once(self)
            .chain(self.layers().into_iter().flat_map(|(l, _)| match l {
                Self::Flat { pieces, .. } => {
                    pieces.iter().flat_map(Self::with_flat_pieces).collect()
                }
                _ => Vec::new(),
            }))
            .collect()
    }

    pub fn lut_files(&self) -> Vec<&Path> {
        self.with_flat_pieces()
            .into_iter()
            .flat_map(VideoPiece::layers)
            .filter_map(|(p, _)| match p {
                VideoPiece::Source { input_lut, .. } => input_lut.as_deref(),
                _ => None,
            })
            .collect()
    }

    pub fn flat_layers_mut(&mut self) -> Vec<&mut VideoPiece> {
        self.layers_mut()
            .into_iter()
            .flat_map(|l| match l {
                Self::Flat { pieces, .. } => Arc::make_mut(pieces)
                    .iter_mut()
                    .flat_map(Self::flat_layers_mut)
                    .collect(),
                _ => vec![l],
            })
            .collect()
    }

    pub fn smooths(&self) -> Vec<Option<&Smooth>> {
        match self {
            Self::Mix { under, over } => under
                .smooths()
                .into_iter()
                .chain(over.iter().map(|o| o.smooth.as_ref()))
                .collect(),
            _ => vec![None],
        }
    }

    pub fn upscales(&self) -> Vec<Upscale> {
        self.layers()
            .into_iter()
            .flat_map(|(l, _)| match l {
                Self::Source { upscale, .. } if !upscale.is_off() => vec![*upscale],
                Self::Flat { pieces, .. } => pieces.iter().flat_map(Self::upscales).collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    pub fn retimes(&self) -> Vec<Retime> {
        self.layers()
            .into_iter()
            .flat_map(|(l, _)| match l {
                Self::Source { image, retime, .. }
                    if !matches!(image, Some(Image::Still)) && !retime.is_nearest() =>
                {
                    vec![*retime]
                }
                Self::Flat { pieces, .. } => pieces.iter().flat_map(Self::retimes).collect(),
                _ => Vec::new(),
            })
            .chain(self.smooths().into_iter().flatten().map(|s| s.retime))
            .collect()
    }

    fn with_over(self, o: Over) -> VideoPiece {
        match self {
            Self::Mix { under, mut over } => {
                over.push(o);
                Self::Mix { under, over }
            }
            under => Self::Mix {
                under: Box::new(under),
                over: vec![o],
            },
        }
    }

    pub fn part(&self, k: i64, frames: i64) -> VideoPiece {
        match self {
            Self::Source {
                media,
                path,
                origin,
                source_frame,
                phase,
                per_frame,
                image,
                pace,
                color_space,
                alpha_mode,
                upscale,
                retime,
                placed,
                cache,
                excluded,
                made,
                input_lut,
                camera_raw,
                ..
            } => {
                let still = matches!(image, Some(Image::Still));
                Self::Source {
                    media: media.clone(),
                    path: path.clone(),
                    origin: *origin,
                    source_frame: source_frame + if still { 0 } else { pace.offset(k) },
                    phase: *phase,
                    per_frame: *per_frame,
                    frames,
                    image: image.clone(),
                    pace: if still { pace.clone() } else { pace.after(k) },
                    color_space: *color_space,
                    alpha_mode: *alpha_mode,
                    upscale: *upscale,
                    retime: *retime,
                    placed: placed.iter().map(|p| p.after(k)).collect(),
                    cache: *cache,
                    excluded: *excluded,
                    made: *made,
                    input_lut: input_lut.clone(),
                    camera_raw: camera_raw.clone(),
                }
            }
            Self::Black { .. } => Self::Black { frames },
            Self::Generated {
                picture,
                placed,
                excluded,
                ..
            } => Self::Generated {
                frames,
                picture: picture.after(k),
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
            },
            Self::Adjustment {
                placed, excluded, ..
            } => Self::Adjustment {
                frames,
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
            },
            Self::Flat {
                pieces,
                skip,
                placed,
                excluded,
                ..
            } => Self::Flat {
                frames,
                pieces: pieces.clone(),
                skip: skip + k,
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
            },
            Self::Mix { under, over } => Self::Mix {
                under: Box::new(under.part(k, frames)),
                over: over
                    .iter()
                    .map(|o| Over {
                        piece: o.piece.part(k, frames),
                        ramp: o.ramp.map(|r| r.after(k)),
                        smooth: o.smooth.clone(),
                    })
                    .collect(),
            },
        }
    }

    fn goes_on_as(&self, next: &VideoPiece) -> bool {
        match (self, next) {
            (Self::Black { .. }, Self::Black { .. }) => true,
            (
                Self::Generated {
                    frames,
                    picture,
                    placed,
                    excluded,
                },
                Self::Generated {
                    picture: p2,
                    placed: l2,
                    excluded: e2,
                    ..
                },
            ) => {
                picture.after(*frames) == *p2
                    && excluded == e2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Adjustment {
                    frames,
                    placed,
                    excluded,
                },
                Self::Adjustment {
                    placed: l2,
                    excluded: e2,
                    ..
                },
            ) => {
                excluded == e2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Source {
                    media,
                    source_frame,
                    phase,
                    per_frame,
                    frames,
                    cache,
                    pace,
                    retime,
                    placed,
                    excluded,
                    input_lut,
                    camera_raw,
                    ..
                },
                Self::Source {
                    media: m2,
                    source_frame: s2,
                    phase: h2,
                    per_frame: f2,
                    cache: c2,
                    pace: p2,
                    retime: r2,
                    placed: l2,
                    excluded: e2,
                    input_lut: i2,
                    camera_raw: r_raw2,
                    ..
                },
            ) => {
                media == m2
                    && phase == h2
                    && per_frame == f2
                    && excluded == e2
                    && retime == r2
                    && input_lut == i2
                    && camera_raw == r_raw2
                    && pace.is_normal()
                    && p2.is_normal()
                    && cache == c2
                    && *source_frame + *frames == *s2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Mix { under, over },
                Self::Mix {
                    under: u2,
                    over: o2,
                },
            ) => {
                let k = self.frames();
                under.goes_on_as(u2)
                    && over.len() == o2.len()
                    && over.iter().zip(o2).all(|(a, b)| {
                        a.ramp.map(|r| r.after(k)) == b.ramp
                            && a.smooth == b.smooth
                            && a.piece.goes_on_as(&b.piece)
                    })
            }
            _ => false,
        }
    }

    fn lengthen(&mut self, more: i64) {
        match self {
            Self::Source { frames, .. }
            | Self::Black { frames, .. }
            | Self::Generated { frames, .. }
            | Self::Adjustment { frames, .. }
            | Self::Flat { frames, .. } => *frames += more,
            Self::Mix { under, over } => {
                under.lengthen(more);
                for o in over {
                    o.piece.lengthen(more);
                }
            }
        }
    }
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

    fn sides(self, share: f64) -> (f64, f64) {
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

    fn track_db(self, pan: f64) -> (f64, f64) {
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
}

impl RenderPlan {
    pub fn broken_composition(&self) -> Option<&str> {
        self.video
            .iter()
            .flat_map(VideoPiece::layers)
            .flat_map(|(layer, _)| layer.placed())
            .find(|p| p.picture.composition.as_ref().is_some_and(|c| !c.shows()))
            .map(|p| p.clip.as_str())
    }

    pub fn changes_light(&self) -> bool {
        let graded = |g: &Option<Grade>| g.as_ref().is_some_and(Grade::is_active);
        self.output_lut.is_some()
            || graded(&self.timeline_grade)
            || self
                .video
                .iter()
                .flat_map(VideoPiece::with_flat_pieces)
                .flat_map(VideoPiece::layers)
                .any(|(p, _)| {
                    matches!(
                        p,
                        VideoPiece::Source {
                            input_lut: Some(_),
                            ..
                        }
                    ) || p.placed().iter().any(|placed| {
                        graded(&placed.picture.grade) || graded(&placed.picture.pre_clip_grade)
                    })
                })
    }

    pub fn lut_stamps(&self) -> BTreeMap<PathBuf, String> {
        let files: BTreeSet<&Path> = self
            .video
            .iter()
            .flat_map(VideoPiece::lut_files)
            .chain(self.output_lut.as_deref())
            .collect();
        files
            .into_iter()
            .map(|f| (f.to_path_buf(), crate::cube::stamp(f)))
            .collect()
    }

    pub fn samples(&self) -> i64 {
        self.fps.frame_to_sample(self.frames, self.sample_rate)
    }

    pub fn output_space(&self, hdr: Option<Hdr>) -> TimelineSpace {
        match hdr {
            Some(h) => TimelineSpace::from_hdr(Some(h)),
            None => {
                let target = self.output_colors.unwrap_or(self.colors);
                if target.is_sdr_range() {
                    target
                } else {
                    TimelineSpace::Sdr
                }
            }
        }
    }

    pub fn force_highest_raw_quality(&mut self) {
        for piece in &mut self.video {
            piece.force_highest_raw_quality();
        }
    }
}

/// How a picture piece walks its source (decision D48): frame `k` of it
/// shows source frame `source_frame + offset(k)`, by the sampling rule
/// (export.md §2): at speed 2 every other frame, at 0.5 each twice, at -1
/// backward, at 0 the first held. Each frame shows the source frame its
/// stretch of the source starts in, counted forward: backward, the bottom
/// of the stretch, as editors show it. Each section of the clip's speed
/// keeps this rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pace {
    /// The sections of the clip's speed.
    pub map: Arc<[Section]>,
    /// Frames of its clip's retimed source before the piece: where in its
    /// pace it starts.
    pub skip: i64,
}

static NORMAL: std::sync::LazyLock<Arc<[Section]>> =
    std::sync::LazyLock::new(|| crate::model::Speed::constant(1.0).sections);

impl Default for Pace {
    fn default() -> Self {
        Self::of(1.0, 0)
    }
}

pub const FRAME_SLACK: f64 = 0.002;

pub fn source_frame(x: f64) -> i64 {
    (x + FRAME_SLACK).floor() as i64
}

pub fn shown_frame(per_frame: Rational, x: f64) -> i64 {
    (x * per_frame.num() as f64 / per_frame.den() as f64 + grid_slack(per_frame)).floor() as i64
}

pub fn grid_slack(per: Rational) -> f64 {
    FRAME_SLACK.min(0.5 / per.den() as f64)
}

pub fn per_frame(m: &Media, project: Rational, fps: Rational) -> Rational {
    m.rate(project).over(fps)
}

impl Pace {
    pub fn of(speed: f64, skip: i64) -> Self {
        if speed == 1.0 {
            return Self::mapped(NORMAL.clone(), skip);
        }
        Self::mapped(crate::model::Speed::constant(speed).sections, skip)
    }

    pub fn mapped(map: Arc<[Section]>, skip: i64) -> Self {
        Self { map, skip }
    }

    pub fn is_normal(&self) -> bool {
        matches!(&*self.map, [s] if s.speed == 1.0)
    }

    fn section(&self, u: i64) -> &Section {
        let i = self.map.partition_point(|s| s.at <= u);
        &self.map[i.saturating_sub(1)]
    }

    fn index(&self, x: f64) -> usize {
        self.map
            .partition_point(|s| s.at as f64 <= x)
            .saturating_sub(1)
    }

    fn linear(&self, i: usize, x: f64) -> f64 {
        let s = &self.map[i];
        s.from + (x - s.at as f64) * s.speed
    }

    fn eased(&self, i: usize) -> bool {
        i > 0 && self.map.get(i).is_some_and(|s| s.ease.is_some())
    }

    pub fn bend(&self, i: usize) -> Option<[f64; 2]> {
        if !self.eased(i) {
            return None;
        }
        let s = &self.map[i];
        let [a, c] = s.ease?;
        let a = if i > 1 {
            a.max((self.map[i - 1].at - s.at) as f64)
        } else {
            a
        };
        let after = self.map.get(i + 1).map_or(f64::INFINITY, |n| {
            let gap = (n.at - s.at) as f64;
            n.ease.map_or(gap, |[b, _]| gap + b.max(-gap))
        });
        Some([a, c.min(after)])
    }

    fn bent(&self, i: usize, x: f64) -> Option<f64> {
        let [a, c] = self.bend(i)?;
        let s = &self.map[i];
        let k = s.at as f64;
        if x <= k + a || x >= k + c {
            return None;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let t: f64 = (lo + hi) / 2.0;
            if a * (1.0 - t).powi(3) + c * t.powi(3) < x - k {
                lo = t;
            } else {
                hi = t;
            }
        }
        let t: f64 = (lo + hi) / 2.0;
        let head = self.linear(i - 1, k + a) - s.from;
        Some(s.from + head * (1.0 - t).powi(3) + c * s.speed * t.powi(3))
    }

    pub fn position(&self, x: f64) -> f64 {
        let i = self.index(x);
        self.bent(i, x)
            .or_else(|| self.bent(i + 1, x))
            .unwrap_or_else(|| self.linear(i, x))
    }

    fn bends(&self, u: i64) -> bool {
        let i = self.index(u as f64);
        [i, i + 1].into_iter().any(|j| {
            self.bend(j).is_some_and(|[a, c]| {
                let k = self.map[j].at as f64;
                (k + a).floor() as i64 <= u && u < (k + c).ceil() as i64
            })
        })
    }

    fn top(&self, u: i64) -> f64 {
        let s = self.section(u);
        if s.speed < 0.0 && self.map.len() == 1 {
            return s.from + (u + 1 - s.at) as f64 * s.speed;
        }
        self.position(u as f64)
    }

    fn frame(&self, u: i64) -> i64 {
        source_frame(self.top(u))
    }

    pub fn speed(&self) -> f64 {
        self.section(self.skip).speed
    }

    pub fn shown(&self) -> i64 {
        self.frame(self.skip)
    }

    pub fn speed_at(&self, k: i64) -> f64 {
        self.section(self.skip + k).speed
    }

    pub fn rate(&self, k: i64) -> f64 {
        let u = self.skip + k;
        if self.bends(u) {
            return self.position((u + 1) as f64) - self.position(u as f64);
        }
        self.section(u).speed
    }

    pub fn steady(&self, k: i64) -> Option<i64> {
        let u = self.skip + k;
        if self.bends(u) {
            return Some(1);
        }
        let (j, s) = self
            .map
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, s)| s.at > u)?;
        let lo = self
            .bend(j)
            .map_or(s.at, |[a, _]| (s.at as f64 + a).floor() as i64);
        Some(lo.max(u + 1) - u)
    }

    pub fn offset(&self, k: i64) -> i64 {
        if self.is_normal() {
            return k;
        }
        self.frame(self.skip + k) - self.frame(self.skip)
    }

    pub fn exact(&self, k: i64) -> f64 {
        if self.is_normal() {
            return k as f64;
        }
        self.top(self.skip + k) - self.frame(self.skip) as f64
    }

    pub fn after(&self, k: i64) -> Self {
        Self::mapped(self.map.clone(), self.skip + k)
    }

    pub fn phase(&self) -> f64 {
        let s = self.section(self.skip);
        if self.is_normal() || s.speed == 0.0 {
            return 0.0;
        }
        (self.top(self.skip) - self.frame(self.skip) as f64).max(0.0)
    }

    pub fn sound(&self, x: f64) -> f64 {
        if let [s] = &*self.map {
            let top = if s.speed < 0.0 { -s.speed } else { 0.0 };
            return self.phase() + top + x * s.speed;
        }
        self.position(self.skip as f64 + x) - self.frame(self.skip) as f64
    }

    pub fn sound_in(&self, k: i64, x: f64) -> f64 {
        let u = self.skip + k;
        if self.bends(u) {
            let at = self.position(u as f64) + (self.skip as f64 + x - u as f64) * self.rate(k);
            return at - self.frame(self.skip) as f64;
        }
        let s = self.section(u);
        s.from + (self.skip as f64 + x - s.at as f64) * s.speed - self.frame(self.skip) as f64
    }
}

impl VideoPiece {
    pub fn position(&self, k: i64) -> i64 {
        match self {
            VideoPiece::Source {
                source_frame,
                phase,
                per_frame,
                pace,
                ..
            } => shown_frame(*per_frame, *source_frame as f64 + phase + pace.exact(k)),
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => 0,
            VideoPiece::Flat { pieces, skip, .. } => {
                let last = pieces.iter().map(VideoPiece::frames).sum::<i64>() - 1;
                (skip + k).min(last).max(0)
            }
            VideoPiece::Mix { under, .. } => under.position(k),
        }
    }

    pub fn late_half(&self, k: i64) -> bool {
        match self {
            VideoPiece::Source { per_frame, .. } => {
                let at = self.exact(k) * per_frame.as_f64() + grid_slack(*per_frame);
                at - at.floor() >= 0.5
            }
            _ => false,
        }
    }

    pub fn exact(&self, k: i64) -> f64 {
        match self {
            VideoPiece::Source {
                source_frame,
                phase,
                pace,
                ..
            } => *source_frame as f64 + phase + pace.exact(k),
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => 0.0,
            VideoPiece::Flat { .. } => self.position(k) as f64,
            VideoPiece::Mix { under, .. } => under.exact(k),
        }
    }

    pub fn force_highest_raw_quality(&mut self) {
        match self {
            VideoPiece::Source { camera_raw, .. } => {
                if let Some(raw) = camera_raw {
                    raw.decode_quality = crate::camera_raw::RawDecodeQuality::Full;
                }
            }
            VideoPiece::Flat { pieces, .. } => {
                let mut v = pieces.to_vec();
                for piece in &mut v {
                    piece.force_highest_raw_quality();
                }
                *pieces = v.into();
            }
            VideoPiece::Mix { under, over } => {
                under.force_highest_raw_quality();
                for o in over {
                    o.piece.force_highest_raw_quality();
                }
            }
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => {}
        }
    }
}

fn raw_for(
    project: &crate::camera_raw::ProjectCameraRaw,
    clip: Option<&crate::camera_raw::ClipCameraRaw>,
    m: &Media,
) -> Option<Box<crate::camera_raw::ResolvedCameraRaw>> {
    let info = m.info.video.as_ref()?.raw.as_ref()?;
    Some(Box::new(crate::camera_raw::ResolvedCameraRaw::resolve(
        project, clip, info, false,
    )))
}

fn push_video(out: &mut Vec<VideoPiece>, piece: VideoPiece) {
    if piece.frames() <= 0 {
        return;
    }
    match out.last_mut() {
        Some(last) if last.goes_on_as(&piece) => last.lengthen(piece.frames()),
        _ => out.push(piece),
    }
}

fn push_audio(out: &mut Vec<AudioPiece>, piece: AudioPiece) {
    if piece.samples() <= 0 {
        return;
    }
    match (out.last_mut(), &piece) {
        (Some(AudioPiece::Silence { samples }), AudioPiece::Silence { samples: more }) => {
            *samples += more
        }
        (
            Some(AudioPiece::Source {
                media,
                stream,
                heard,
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
                media: m2,
                stream: st2,
                heard: h2,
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
        ) if media == m2
            && stream == st2
            && heard == h2
            && gain_db == g2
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
            && *source_sample + *samples == *s2 =>
        {
            *samples += n2
        }
        _ => out.push(piece),
    }
}

impl Project {
    pub(crate) fn media_origin(&self, media: &str) -> Result<(PathBuf, f64)> {
        Ok(origin_of(found(self.media(media), media)?))
    }

    pub fn media_image(&self, media: &str) -> Option<Image> {
        image_of(self.media(media)?)
    }
}

fn found<'a>(m: Option<&'a Media>, id: &str) -> Result<&'a Media> {
    m.ok_or_else(|| Error::not_found(format!("no media {id}")))
}

fn origin_of(m: &Media) -> (PathBuf, f64) {
    (m.path.clone(), m.origin())
}

pub fn retime_of(c: &Clip, t: i64, m: &Media, s: &Settings) -> Retime {
    retime_at(c.retime, c.speed_at(t), m, s)
}

pub fn retime_at(chosen: ClipRetime, speed: f64, m: &Media, s: &Settings) -> Retime {
    let lands = m.info.video.as_ref().is_some_and(|v| {
        let step = speed * v.fps.as_f64() / s.fps.as_f64();
        (step - step.round()).abs() < 1e-9
    });
    if lands || m.is_still() {
        return Retime::Nearest;
    }
    let slow = speed > 0.0 && speed < 1.0;
    let auto = match slow {
        true => Retime::ai_here(),
        false => Retime::Nearest,
    };
    chosen
        .process()
        .or_else(|| s.retime.process())
        .unwrap_or(auto)
}

pub fn upscale_of(m: MediaUpscale, s: &Settings) -> Upscale {
    Upscale {
        on: m.on,
        sharpness: m.sharpness,
        upscaler: m.upscaler.upscaler().unwrap_or(s.upscaler.upscaler()),
    }
}

pub fn image_of(m: &Media) -> Option<Image> {
    let v = m.info.video.as_ref()?;
    match &m.sequence {
        Some(s) => Some(Image::Sequence(Box::new(Numbered {
            pattern: m.path.parent().unwrap_or(Path::new("")).join(&s.pattern),
            first: s.first,
            count: s.count,
            rate: v.fps,
        }))),
        None if v.still => Some(Image::Still),
        None => None,
    }
}

pub(crate) fn plays_inside(p: &Project, c: &Clip) -> bool {
    p.clip_compound(c).is_some_and(|k| match c.video {
        true => !k.tracks.is_empty() && k.has_picture(),
        false => !k.tracks.is_empty() && k.has_sound(),
    })
}

#[derive(Debug, Clone)]
struct Edge {
    frames: (i64, i64),
    falling: bool,
    smooth: bool,
    crossing: Option<Placed>,
    modes: (i64, Vec<CompositeMode>),
}

impl Edge {
    fn of(
        p: &Project,
        d: &transitions::Playing,
        falling: bool,
        (side, over, inside): (Option<&Clip>, (i64, i64), bool),
    ) -> Self {
        let modes = (over.0..over.1)
            .map(|t| side.map_or(CompositeMode::Normal, |c| mode_at(p, c, t)))
            .collect();
        Self {
            frames: span_of(d, falling),
            falling,
            smooth: matches!(
                transitions::kind_of(d.transition),
                Some(PictureTransition::SmoothCut { .. })
            ),
            crossing: crossing(d, inside),
            modes: (over.0, modes),
        }
    }

    fn ramp(&self, now: i64, held: bool) -> Ramp {
        Ramp {
            at: now - self.frames.0,
            of: self.frames.1 - self.frames.0,
            falling: self.falling,
            held,
            moved: self.crossing.as_ref().is_some_and(|c| c.moving.is_some()),
        }
    }

    fn crossed(&self, x: i64, ramp: Ramp) -> Option<Placed> {
        let mut c = self.crossing.as_ref()?.after(x - self.frames.0);
        let (from, modes) = &self.modes;
        c.picture.composite_mode = modes
            .get((self.frames.0 + ramp.at - from) as usize)
            .copied()
            .filter(|m| *m != CompositeMode::Normal && !m.is_matte());
        Some(Placed {
            ramp: ramp.moved.then_some(Ramp {
                falling: false,
                ..ramp
            }),
            ..c
        })
    }
}

#[derive(Debug, Clone)]
struct Around {
    placed: Placed,
    held: Option<i64>,
    edges: Vec<Edge>,
    opened: usize,
}

impl Around {
    fn at(&self, x: i64) -> Vec<Placed> {
        let now = self.held.unwrap_or(x);
        let mut own = self.placed.after(x);
        let edge = self
            .edges
            .iter()
            .find(|e| e.frames.0 <= now && now < e.frames.1);
        let Some(edge) = edge else {
            return vec![own];
        };
        let ramp = edge.ramp(now, self.held.is_some());
        own.ramp = Some(ramp);
        let crossed = edge.crossed(x, ramp);
        if crossed.is_some() {
            own.picture.composite_mode = None;
        }
        std::iter::once(own).chain(crossed).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Fading {
    frames: (i64, i64),
    falling: bool,
    curve: Curve,
}

#[derive(Debug, Clone, Default)]
struct Nest {
    outer: Vec<Around>,
    run: Option<Run>,
    flat: Option<Box<Clip>>,
    opened: usize,
}

fn run_of(c: &Clip, run: Option<Run>) -> Run {
    run.unwrap_or(Run {
        at: -c.start,
        of: c.duration,
        held: false,
    })
}

#[derive(Debug, Clone, Copy)]
struct Shown {
    from: i64,
    to: i64,
    held: Option<i64>,
}

const EVERY_FRAME: Shown = Shown {
    from: i64::MIN,
    to: i64::MAX,
    held: None,
};

#[derive(Debug, Clone)]
struct Inner {
    nests: Vec<Nest>,
    shown: Shown,
    fades: Vec<Fading>,
    host: Option<usize>,
    quiet: bool,
}

type Within = Vec<Inner>;
type PlannedAudio = (Vec<Vec<AudioPiece>>, Vec<LaneTrack>, Vec<Strip>);

pub const NESTED: usize = 8;

type Nesting<'a> = (Option<&'a Nest>, &'a [Placed]);

fn visible(t: &Track, c: &Clip) -> bool {
    t.video_enabled && c.enabled && c.video && (!c.is_block() || c.generates() || c.adjustment)
}

fn pictures_at<'a>(p: &'a Project, c: &Clip, t: i64, depth: usize) -> Vec<&'a Clip> {
    if depth == 0 {
        return Vec::new();
    }
    p.clip_compound(c)
        .into_iter()
        .flat_map(|k| {
            p.compound_tracks(k)
                .iter()
                .filter(move |n| crate::ops::compound::plays_track(k, c, n))
        })
        .filter(|n| n.kind == TrackKind::Video)
        .filter_map(|n| {
            let x = &n.clips[n.clip_covering(t)?];
            shown_inside(p, n, x, t, depth).then_some(x)
        })
        .collect()
}

fn shown_inside(p: &Project, n: &Track, x: &Clip, t: i64, depth: usize) -> bool {
    let holds =
        n.video_enabled && x.enabled && !pictures_at(p, x, x.source_at(t), depth - 1).is_empty();
    visible(n, x) || holds
}

fn crosses_inside(p: &Project, c: &Clip, t: i64) -> bool {
    p.clip_compound(c)
        .into_iter()
        .flat_map(|k| {
            p.compound_tracks(k)
                .iter()
                .filter(move |n| crate::ops::compound::plays_track(k, c, n))
        })
        .filter(|n| n.kind == TrackKind::Video && !n.transitions.is_empty())
        .any(|n| {
            transitions::playing(p, n, transitions::mixes)
                .iter()
                .any(|d| {
                    let side =
                        |x: &Option<&Clip>| x.is_some_and(|x| shown_inside(p, n, x, t, NESTED));
                    d.frames.0 <= t && t < d.frames.1 && (side(&d.before) || side(&d.after))
                })
        })
}

fn mode_at(p: &Project, c: &Clip, t: i64) -> CompositeMode {
    let own = c
        .picture
        .as_ref()
        .map_or(CompositeMode::Normal, |x| x.mode());
    let inner = c.source_at(t);
    match pictures_at(p, c, inner, NESTED).as_slice() {
        [only] if own == CompositeMode::Normal && !crosses_inside(p, c, inner) => {
            mode_at(p, only, inner)
        }
        _ => own,
    }
}

fn widened(c: &Clip, (from, to): (i64, i64)) -> Clip {
    let mut wide = c.clone();
    wide.move_head(-(c.start - from).max(0));
    wide.duration += (to - c.end()).max(0);
    wide
}

fn without_mode(c: &Clip) -> Option<Clip> {
    let moded = c.picture.as_ref()?.composite_mode.is_some();
    moded.then(|| {
        let mut bare = c.clone();
        if let Some(p) = &mut bare.picture {
            p.composite_mode = None;
        }
        bare
    })
}

fn crossing(d: &transitions::Playing, inside: bool) -> Option<Placed> {
    let moving = Move::of(d);
    let joins = inside
        || moving.is_some()
        || transitions::dip_of(d.transition).is_some()
        || (d.before.is_some() && d.after.is_some());
    joins.then(|| Placed {
        clip: d.transition.id.clone(),
        picture: Picture::default(),
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: true,
        moving,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    })
}

fn span_of(d: &transitions::Playing, falling: bool) -> (i64, i64) {
    let mid = middle(d.frames);
    match (transitions::dip_of(d.transition).is_some(), falling) {
        (false, _) => d.frames,
        (true, true) => (d.frames.0, mid),
        (true, false) => (mid, d.frames.1),
    }
}

fn sides_at<'a>(d: &transitions::Playing<'a>, now: i64) -> Vec<(Option<&'a Clip>, bool)> {
    [(d.before, true), (d.after, false)]
        .into_iter()
        .filter(|(_, falling)| {
            let (from, to) = span_of(d, *falling);
            from <= now && now < to
        })
        .collect()
}

fn edges_on(p: &Project, t: &Track) -> HashMap<String, Vec<Edge>> {
    let mut edges: HashMap<String, Vec<Edge>> = HashMap::new();
    if !t.clips.iter().any(|c| plays_inside(p, c)) {
        return edges;
    }
    for d in transitions::playing(p, t, joins_compound) {
        for (side, falling) in [(d.before, true), (d.after, false)] {
            let Some(c) = side.filter(|c| plays_inside(p, c)) else {
                continue;
            };
            edges.entry(c.id.clone()).or_default().push(Edge::of(
                p,
                &d,
                falling,
                (d.before.or(d.after), span_of(&d, falling), false),
            ));
        }
    }
    edges
}

fn edge_fades(p: &Project) -> HashMap<String, Vec<Fading>> {
    let mut fades: HashMap<String, Vec<Fading>> = HashMap::new();
    for t in p
        .tracks
        .iter()
        .filter(|t| t.clips.iter().any(|c| plays_inside(p, c)))
    {
        for d in transitions::cross_fades(p, t) {
            let Some(curve) = transitions::cross_fade(d.transition) else {
                continue;
            };
            for (side, falling) in [(d.before, true), (d.after, false)] {
                let Some(c) = side.filter(|c| plays_inside(p, c)) else {
                    continue;
                };
                let blocks = match c.video {
                    true => p.tied(&c.id),
                    false => vec![c.id.clone()],
                };
                let fading = Fading {
                    frames: d.frames,
                    falling,
                    curve,
                };
                for block in blocks {
                    let held = fades.entry(block).or_default();
                    if !held.contains(&fading) {
                        held.push(fading);
                    }
                }
            }
        }
    }
    fades
}

fn joins_compound(t: &Transition) -> bool {
    transitions::kind_of(t).is_some()
}

fn touches_compound(p: &Project, t: &Track, x: &Transition) -> bool {
    [&x.from, &x.to]
        .into_iter()
        .flatten()
        .any(|id| t.clips.iter().any(|c| &c.id == id && plays_inside(p, c)))
}

fn nest_in<'a>(inner: Option<&'a Inner>, t: &Track, c: &Clip) -> Option<&'a Nest> {
    inner?
        .nests
        .get(t.clips.iter().position(|x| std::ptr::eq(x, c))?)
}

fn whole<'a>(nest: Option<&'a Nest>, c: &'a Clip) -> &'a Clip {
    nest.and_then(|n| n.flat.as_deref()).unwrap_or(c)
}

fn hollow(p: &Project, c: &Clip, hollows: &HashMap<String, String>) -> Clip {
    let mut hollow = c.clone();
    hollow.compound = c
        .compound
        .as_deref()
        .and_then(|id| hollows.get(id))
        .cloned();
    let mode = mode_at(p, c, c.end() - 1);
    if mode != CompositeMode::Normal {
        hollow.picture.get_or_insert_default().composite_mode = Some(mode);
    }
    hollow
}

fn reached(c: &Clip, sides: impl Iterator<Item = ((i64, i64), bool)>) -> (i64, i64) {
    sides.fold(
        (c.start, c.end()),
        |(from, to), ((a, b), falling)| match falling {
            true => (from, b),
            false => (a, to),
        },
    )
}

fn split_at_fades(runs: Vec<(i64, i64)>, fades: &[Fading]) -> Vec<(i64, i64)> {
    let marks: Vec<i64> = fades
        .iter()
        .flat_map(|f| [f.frames.0, f.frames.1])
        .collect();
    let mut out = Vec::new();
    for (mut x, y) in runs {
        let mut inside: Vec<i64> = marks.iter().copied().filter(|m| x < *m && *m < y).collect();
        inside.sort_unstable();
        inside.dedup();
        for m in inside {
            out.push((x, m));
            x = m;
        }
        out.push((x, y));
    }
    out
}

fn offline(p: &Project) -> Option<Project> {
    let gone: HashSet<&str> = (p.media.iter())
        .filter(|m| m.removed)
        .map(|m| m.id.as_str())
        .collect();
    if gone.is_empty() {
        return None;
    }
    let mut out = p.clone();
    for t in &mut out.tracks {
        slated(&mut t.clips, &gone);
    }
    for k in &mut out.compounds {
        for t in &mut k.tracks {
            slated(&mut t.clips, &gone);
        }
    }
    Some(out)
}

fn grouped(p: &Project) -> Option<Project> {
    let tracks = || {
        (p.tracks.iter())
            .chain(p.compounds.iter().flat_map(|k| k.tracks.iter()))
            .flat_map(|t| t.clips.iter())
    };
    let acts = |c: &Clip| crate::ops::color_groups::graded(p, c).is_some();
    if !tracks().any(acts) {
        return None;
    }
    let mut out = p.clone();
    for t in out.tracks.iter_mut() {
        joined(p, &mut t.clips);
    }
    for k in out.compounds.iter_mut() {
        for t in k.tracks.iter_mut() {
            joined(p, &mut t.clips);
        }
    }
    Some(out)
}

fn joined(p: &Project, clips: &mut [Clip]) {
    for c in clips {
        let Some((pre, grade)) = crate::ops::color_groups::graded(p, c) else {
            continue;
        };
        c.color_group = None;
        let mut picture = c.picture.take().map(Shared::into_inner).unwrap_or_default();
        picture.pre_clip_grade = pre;
        picture.grade = grade;
        c.picture = Some(picture.into());
    }
}

fn slated(clips: &mut [Clip], gone: &HashSet<&str>) {
    for c in clips {
        if gone.contains(c.media.as_str()) {
            c.audio = None;
            c.picture = (c.picture.take())
                .map(|p| Picture {
                    composite_mode: p.composite_mode,
                    opacity: p.opacity,
                    opacity_keys: p.opacity_keys.clone(),
                    ..Picture::default()
                })
                .filter(|p| !p.is_usual())
                .map(Into::into);
        }
    }
}

fn push_sound_channels(
    out: &Project,
    y: Clip,
    nest: Nest,
    channels: &[u32],
    passes: &mut Vec<Vec<(Clip, Nest)>>,
) {
    if channels.is_empty() {
        if passes.is_empty() {
            passes.push(Vec::new());
        }
        passes[0].push((y, nest));
        return;
    }
    let Some(m) = out.media(&y.media) else {
        if passes.is_empty() {
            passes.push(Vec::new());
        }
        passes[0].push((y, nest));
        return;
    };
    let mut by_stream: Vec<(u32, Vec<u32>, Vec<u32>)> = Vec::new();
    for (slot, &ch) in channels.iter().enumerate() {
        if let Some((s, sc)) = m.info.of_embedded(ch + 1) {
            if let Some((_, list, slots)) = by_stream.iter_mut().find(|(id, _, _)| *id == s) {
                list.push(sc);
                slots.push(slot as u32);
            } else {
                by_stream.push((s, vec![sc], vec![slot as u32]));
            }
        }
    }
    let multi = by_stream.len() > 1;
    for (pi, (stream, chs, slots)) in by_stream.into_iter().enumerate() {
        if passes.len() <= pi {
            passes.push(Vec::new());
        }
        let mut cp = y.clone();
        if let Some(au) = cp.audio.as_mut() {
            au.stream = stream;
            au.channels = chs;
        }
        let sequential = slots.iter().enumerate().all(|(i, &s)| s == i as u32);
        cp.sound_channels = if multi || !sequential {
            slots
        } else {
            Vec::new()
        };
        passes[pi].push((cp, nest.clone()));
    }
}

fn expanded(p: &Project) -> Option<(Project, Within)> {
    let holds = |p: &Project| {
        p.tracks
            .iter()
            .any(|t| t.clips.iter().any(|c| plays_inside(p, c)))
    };
    let has_open_multi = p.open_compound().is_some_and(|k| k.multicam)
        && p.tracks.iter().any(|t| {
            t.kind == TrackKind::Audio
                && t.clips
                    .iter()
                    .any(|c| c.audio.is_some() && !c.sound_channels.is_empty())
        });
    if !holds(p) && !has_open_multi {
        return None;
    }
    let mut out = p.clone();
    let host_fps = out.fps();
    let mut compounds = std::mem::take(&mut out.compounds);
    for k in &mut compounds {
        if let Some(r) = crate::ops::conform::Rates::new(k.fps, host_fps) {
            for t in &mut k.tracks {
                crate::ops::conform::track(p, t, r);
            }
            k.frames = r.frame(k.frames);
            k.fps = host_fps;
        }
    }
    out.compounds = compounds;
    let mut hollows = HashMap::new();
    let existing: Vec<_> = out
        .compounds
        .iter()
        .filter(|k| !k.tracks.is_empty())
        .map(|k| (k.id.clone(), k.fps, k.drop_frame, k.start_tc, k.frames))
        .collect();
    for (cid, fps, drop_frame, start_tc, frames) in existing {
        let hid = out.alloc_compound_id();
        out.compounds.push(Compound {
            id: hid.clone(),
            name: String::new(),
            bin: String::new(),
            removed: true,
            sequence_id: hid.clone(),
            fps,
            drop_frame,
            start_tc,
            frames,
            tracks: SharedVec::new(),
            marks: Default::default(),
            markers: Vec::new(),
            kept_otio: None,
            multicam: false,
            multicam_audio: Default::default(),
        });
        hollows.insert(cid, hid);
    }
    let mut within: Within = out
        .tracks
        .iter()
        .map(|t| Inner {
            nests: vec![Nest::default(); t.clips.len()],
            shown: EVERY_FRAME,
            fades: Vec::new(),
            host: None,
            quiet: false,
        })
        .collect();
    let mut opened = 0;
    for _ in 0..NESTED {
        if !holds(&out) {
            break;
        }
        let (mut tracks, mut placed) = (Vec::new(), Vec::new());
        let mut moved = Vec::with_capacity(out.tracks.len());
        let fades = edge_fades(&out);
        for (t, w) in out.tracks.iter().zip(&within) {
            let at = tracks.len();
            moved.push(at);
            let edges = edges_on(&out, t);
            let (mut host, mut host_within) = (t.clone(), Vec::new());
            host.clips.clear();
            host.transitions.retain(|x| {
                t.kind == TrackKind::Audio || joins_compound(x) || !touches_compound(&out, t, x)
            });
            let mut inner = Vec::new();
            for (c, nest) in t.clips.iter().zip(&w.nests) {
                if !plays_inside(&out, c) {
                    host.clips.push(c.clone());
                    host_within.push(nest.clone());
                    continue;
                }
                if !c.enabled {
                    continue;
                }
                host.clips.push(hollow(&out, c, &hollows));
                opened += 1;
                let own = c.picture.as_deref().cloned().unwrap_or_default();
                let edges = edges.get(&c.id).cloned().unwrap_or_default();
                let smooth = edges.iter().any(|e| e.smooth);
                let crossed = !edges.is_empty();
                let fading = fades.get(&c.id).cloned().unwrap_or_default();
                let (from, to) = reached(
                    c,
                    edges
                        .iter()
                        .map(|e| (e.frames, e.falling))
                        .chain(fading.iter().map(|f| (f.frames, f.falling))),
                );
                let mut own_placed = Placed::of(c, own, run_of(c, nest.run));
                attach_follows(&out, c, &mut own_placed, (c.start, c.end()));
                let chain: Vec<Around> = std::iter::once(Around {
                    placed: own_placed,
                    held: w.shown.held,
                    edges,
                    opened,
                })
                .chain(nest.outer.iter().cloned())
                .collect();
                let (head, tail) = ((c.start - from).max(0), (to - c.end()).max(0));
                let wide = widened(c, (c.start - head, c.end() + tail));
                let wide = &wide;
                host_within.push(match smooth {
                    true => Nest {
                        outer: nest.outer.clone(),
                        run: nest.run,
                        flat: Some(Box::new(wide.clone())),
                        opened,
                    },
                    false => Nest {
                        flat: crossed.then(|| Box::new(wide.clone())),
                        ..Nest::default()
                    },
                });
                let k = out.clip_compound(c).expect("plays inside");
                let cut = stretches(wide, t.kind);
                let parts = if cut.is_empty() {
                    std::slice::from_ref(wide)
                } else {
                    cut.as_slice()
                };
                let derived = crate::ops::compound::played_tracks(k, c, t.kind);
                let inner_solo = derived.iter().any(|n| n.solo);
                let host = out.vca_level(t.vca.as_deref());
                let playing = parts
                    .iter()
                    .flat_map(|part| derived.iter().map(move |n| (part, n)));
                for (part, n) in playing {
                    let mut v = n.clone();
                    v.id = t.id.clone();
                    v.duck = None;
                    if let Some(d) = v.dynamics.as_mut() {
                        d.sidechain.on = false;
                    }
                    v.muted |= out.held_muted(t)
                        || host.muted
                        || !n.in_mix(n.muted, VcaLevel::default(), inner_solo);
                    v.solo = t.solo || host.solo;
                    v.solo_safe = t.solo_safe;
                    v.video_enabled &= t.video_enabled;
                    v.render_cache &= t.render_cache;
                    if k.multicam && t.kind == TrackKind::Audio {
                        v.format = t.format;
                    }
                    let laid = inner_layout(&out, n, part);
                    let mut passes: Vec<Vec<(Clip, Nest)>> = Vec::new();
                    if k.multicam && t.kind == TrackKind::Audio {
                        for (y, run) in laid.clips {
                            let nest = Nest {
                                outer: chain.clone(),
                                run: Some(run),
                                flat: None,
                                opened: 0,
                            };
                            let chs: Vec<u32> = if !c.sound_channels.is_empty() {
                                c.sound_channels.clone()
                            } else {
                                y.sound_channels.clone()
                            };
                            push_sound_channels(&out, y, nest, &chs, &mut passes);
                        }
                    } else {
                        let clips: Vec<(Clip, Nest)> = laid
                            .clips
                            .into_iter()
                            .map(|(y, run)| {
                                let nest = Nest {
                                    outer: chain.clone(),
                                    run: Some(run),
                                    flat: None,
                                    opened: 0,
                                };
                                (y, nest)
                            })
                            .collect();
                        passes.push(clips);
                    }
                    let held = laid.held.then_some(part.start).or(w.shown.held);
                    let shown = match w.shown.held {
                        Some(_) => Shown { held, ..w.shown },
                        None => Shown {
                            from: w.shown.from.max(from).max(part.start),
                            to: w.shown.to.min(to).min(part.end()),
                            held,
                        },
                    };
                    let fades: Vec<Fading> = w.fades.iter().chain(&fading).copied().collect();
                    let quiet = !n.in_mix(n.muted, VcaLevel::default(), inner_solo);
                    for mut clips in passes {
                        let mut track_pass = v.clone();
                        track_pass.transitions = laid.transitions.clone();
                        clips.sort_by_key(|(y, _)| y.start);
                        let (clips, nests) = clips.into_iter().unzip();
                        track_pass.clips = clips;
                        inner.push((
                            track_pass,
                            Inner {
                                nests,
                                shown,
                                fades: fades.clone(),
                                host: Some(at),
                                quiet,
                            },
                        ));
                    }
                }
            }
            tracks.push(host);
            placed.push(Inner {
                nests: host_within,
                shown: w.shown,
                fades: w.fades.clone(),
                host: w.host.map(|h| moved[h]),
                quiet: w.quiet,
            });
            for (v, chains) in inner {
                tracks.push(v);
                placed.push(chains);
            }
        }
        out.tracks = tracks.into();
        within = placed;
    }
    if has_open_multi {
        let mut tracks = Vec::new();
        let mut placed = Vec::new();
        let mut moved = vec![0usize; out.tracks.len()];
        for (ti, t) in out.tracks.iter().enumerate() {
            let w = &within[ti];
            let at = tracks.len();
            moved[ti] = at;
            if w.host.is_some()
                || t.kind != TrackKind::Audio
                || !t
                    .clips
                    .iter()
                    .any(|c| c.audio.is_some() && !c.sound_channels.is_empty())
            {
                tracks.push(t.clone());
                placed.push(Inner {
                    host: w.host.map(|h| moved[h]),
                    ..w.clone()
                });
                continue;
            }
            let mut passes: Vec<Vec<(Clip, Nest)>> = Vec::new();
            for (ci, y) in t.clips.iter().enumerate() {
                let nest = w.nests.get(ci).cloned().unwrap_or_default();
                let chs = y.sound_channels.clone();
                push_sound_channels(&out, y.clone(), nest, &chs, &mut passes);
            }
            let mut host = t.clone();
            host.clips.clear();
            let mut iter = passes.into_iter();
            let mut host_nests = Vec::new();
            if let Some(mut first) = iter.next() {
                first.sort_by_key(|(y, _)| y.start);
                let (clips, nests) = first.into_iter().unzip();
                host.clips = clips;
                host_nests = nests;
            }
            tracks.push(host);
            placed.push(Inner {
                nests: host_nests,
                host: None,
                ..w.clone()
            });
            for mut extra in iter {
                extra.sort_by_key(|(y, _)| y.start);
                let (clips, nests) = extra.into_iter().unzip();
                let mut tr = t.clone();
                tr.clips = clips;
                tracks.push(tr);
                placed.push(Inner {
                    nests,
                    shown: w.shown,
                    fades: w.fades.clone(),
                    host: Some(at),
                    quiet: w.quiet,
                });
            }
        }
        out.tracks = tracks.into();
        within = placed;
    }
    Some((out, within))
}

pub(crate) fn stretches(c: &Clip, kind: TrackKind) -> Vec<Clip> {
    if c.constant_speed().is_some() {
        return Vec::new();
    }
    let pace = c.pace();
    let mut spans: Vec<(i64, i64)> = Vec::new();
    let mut way = 0.0;
    for (a, b) in c.runs(c.start, c.end()) {
        let v = pace.rate(a - c.start);
        match spans.last_mut() {
            Some((_, end)) if kind == TrackKind::Audio && v * way >= 0.0 => *end = b,
            _ => {
                spans.push((a, b));
                way = 0.0;
            }
        }
        if v != 0.0 {
            way = v;
        }
    }
    spans
        .into_iter()
        .map(|(a, b)| {
            let mut part = c.clone();
            part.move_head(a - c.start);
            part.duration = b - a;
            part
        })
        .collect()
}

struct Laid {
    clips: Vec<(Clip, Run)>,
    transitions: Vec<Transition>,
    held: bool,
}

fn inner_layout(p: &Project, n: &Track, c: &Clip) -> Laid {
    let cuts = transitions::Cuts::of(p, n);
    let (first, last) = c.shown();
    let reached: Vec<(&Transition, i64)> = n
        .transitions
        .iter()
        .filter_map(|t| Some((t, cuts.place(p, t)?)))
        .filter(|(t, cut)| cut - t.before < last && cut + t.after > first)
        .collect();
    let pace = c.pace();
    let rates: Vec<f64> = c
        .runs(c.start, c.end())
        .iter()
        .map(|(a, _)| pace.rate(a - c.start))
        .collect();
    let speed = rates.iter().copied().find(|v| *v != 0.0).unwrap_or(0.0);
    if speed == 0.0 {
        return match reached.first().filter(|_| n.kind == TrackKind::Video) {
            Some(&(t, cut)) => held_on(n, c, t, cut),
            None => Laid {
                clips: n.clips.iter().filter_map(|x| inside(x, c)).collect(),
                transitions: Vec::new(),
                held: false,
            },
        };
    }
    let (lo, hi) = reached.iter().fold((first, last), |(lo, hi), (t, cut)| {
        (lo.min(cut - t.before), hi.max(cut + t.after))
    });
    let room =
        |frames: i64, part: f64, rate: Option<&f64>| match (frames, rate.copied().unwrap_or(speed))
        {
            (0, _) | (_, 0.0) => 0,
            (n, v) => ((n as f64 + part) / v.abs()).ceil() as i64,
        };
    let (early, late) = (rates.first(), rates.last());
    let (near, far) = match n.kind {
        TrackKind::Video if speed > 0.0 => {
            let past = |k: i64| {
                let u = pace.skip + k;
                let rest = pace.position(u as f64) - pace.frame(u) as f64;
                if rest > FRAME_SLACK { rest } else { 0.0 }
            };
            let step = late.copied().unwrap_or(speed);
            (past(0), (1.0 - past(c.duration - 1) - step).max(0.0))
        }
        _ => (0.0, 0.0),
    };
    let (head, tail) = match speed > 0.0 {
        true => (room(first - lo, near, early), room(hi - last, far, late)),
        false => (room(hi - last, 0.0, early), room(first - lo, 0.0, late)),
    };
    let wide = (head > 0 || tail > 0).then(|| {
        let mut wide = c.clone();
        if n.kind == TrackKind::Video {
            let other = |k: i64| pace.speed_at(k) != pace.speed_at(0);
            at_own_speed(
                &mut wide,
                (1..=head).any(|k| other(-k)),
                (0..tail).any(|k| other(c.duration + k)),
                c.duration + tail,
            );
        }
        wide.move_head(-head);
        wide.duration += tail;
        wide
    });
    let wide = wide.as_ref().unwrap_or(c);
    let shown = |frames: i64| (frames as f64 / speed.abs()).floor() as i64;
    let seen_in = |a: i64, b: i64| {
        (0..wide.duration)
            .filter(|&k| (a..b).contains(&wide.source_at(wide.start + k)))
            .count() as i64
    };
    Laid {
        clips: n.clips.iter().filter_map(|x| inside(x, wide)).collect(),
        transitions: reached
            .into_iter()
            .map(|(t, cut)| {
                let mut t = t.clone();
                (t.before, t.after) = if rates.len() > 1 {
                    (seen_in(cut - t.before, cut), seen_in(cut, cut + t.after))
                } else {
                    (shown(t.before), shown(t.after))
                };
                if speed < 0.0 {
                    std::mem::swap(&mut t.from, &mut t.to);
                    std::mem::swap(&mut t.before, &mut t.after);
                }
                t
            })
            .collect(),
        held: false,
    }
}

fn at_own_speed(c: &mut Clip, back: bool, on: bool, reach: i64) {
    let pace = c.pace();
    let Some(s) = c.speed.as_mut().filter(|_| back || on) else {
        return;
    };
    let own = Section {
        at: s.skip,
        from: pace.position(s.skip as f64),
        speed: pace.rate(0),
        ease: None,
    };
    let earlier = s.sections.iter().filter(|x| !back && x.at < own.at);
    let later = s.sections.iter().filter(|x| !on && x.at > own.at);
    let mut sections: Vec<Section> = earlier.chain([&own]).chain(later).copied().collect();
    if sections.len() == 1 {
        sections.push(Section {
            at: own.at + reach,
            from: own.from + reach as f64 * own.speed,
            ..own
        });
    }
    s.sections = sections.into();
}

fn held_on(n: &Track, c: &Clip, t: &Transition, cut: i64) -> Laid {
    let on = c.source_at(c.start);
    let a = c.start - (on - (cut - t.before));
    let m = a + t.before;
    let side = |id: &Option<String>, (s, e): (i64, i64)| {
        let x = n.clips.iter().find(|x| Some(&x.id) == id.as_ref())?;
        let mut at = c.clone();
        (at.start, at.duration) = (s, e - s);
        if let Some(speed) = at.speed.as_mut() {
            speed.sections = crate::model::Speed::constant(0.0).sections;
        }
        seen(x, &at, (on, on + 1))
    };
    let clips = [
        side(&t.from, (a.min(m - 1), m)),
        side(&t.to, (m, (m + t.after).max(m + 1))),
    ];
    Laid {
        clips: clips.into_iter().flatten().collect(),
        transitions: vec![t.clone()],
        held: true,
    }
}

fn flat_pieces(
    p: &Project,
    t: &Track,
    whole: &Clip,
    frames: (i64, i64),
) -> Result<Arc<[VideoPiece]>> {
    let mut clip = whole.clone();
    clip.audio = None;
    let mut track = t.clone();
    track.clips = vec![clip].into();
    track.transitions.clear();
    let mut alone = p.clone();
    alone.tracks = vec![track].into();
    let (plan, _) = plan_lanes(&alone, frames.0, frames.1, false)?;
    Ok(plan.video.into())
}

fn outer_at(nest: Option<&Nest>, x: i64) -> Vec<Placed> {
    nest.iter()
        .flat_map(|n| &n.outer)
        .flat_map(|a| a.at(x))
        .collect()
}

fn placed_of(
    c: &Clip,
    nest: Option<&Nest>,
    fills: bool,
    crossed: &[Placed],
    x: i64,
) -> Vec<Placed> {
    let outer = outer_at(nest, x);
    let own = c.picture.clone().filter(|x| !x.is_usual());
    if own.is_none() && outer.is_empty() && fills && crossed.is_empty() {
        return Vec::new();
    }
    let run = run_of(c, nest.and_then(|n| n.run)).after(x);
    let own = Placed::at(c, own.map(Shared::into_inner).unwrap_or_default(), run, x);
    std::iter::once(own)
        .chain(crossed.iter().cloned())
        .chain(outer)
        .collect()
}

pub(crate) fn inside(x: &Clip, c: &Clip) -> Option<(Clip, Run)> {
    seen(x, c, (x.start, x.end()))
}

struct PaceStep {
    at: i64,
    end: i64,
    source: i64,
    rate: f64,
}

fn paced_keys(y: &mut Clip, c: &Clip, k0: i64, first_key: i64) {
    let pace = c.pace();
    let steps: Vec<PaceStep> = c
        .runs(c.start, c.end())
        .into_iter()
        .map(|(a, b)| PaceStep {
            at: a - c.start,
            end: b - c.start,
            source: c.source_at(a),
            rate: pace.rate(a - c.start),
        })
        .collect();
    let moving: Vec<&PaceStep> = steps.iter().filter(|s| s.rate != 0.0).collect();
    let (Some(first), Some(last)) = (moving.first(), moving.last()) else {
        let held = first_key as f64;
        y.picture = y.picture.take().map(|p| p.sampled(held).into());
        y.title = y.title.take().map(|t| t.sampled(held));
        return;
    };
    let forward = first.rate > 0.0;
    let tail = c.duration - last.end;
    let from = c.source_at(c.start + k0) - first_key;
    let to = y.content_at(y.start) - k0;
    let past = |q: i64| {
        moving.partition_point(|s| {
            if forward {
                s.source <= q
            } else {
                s.source >= q
            }
        })
    };
    let section = |q: i64| moving[past(q).saturating_sub(1)];
    let conv = |k: i64| {
        let q = from + k;
        if let Some(s) = steps.iter().find(|s| s.source == q) {
            return to + s.at;
        }
        let s = section(q);
        let at = if past(q) == 0 { 0 } else { s.at };
        let t = at + ((q - s.source) as f64 / s.rate).round() as i64;
        to + if t > last.end { t + tail } else { t }
    };
    let ratio = |k: i64| 1.0 / section(from + k).rate;
    let splits: Vec<i64> = steps[1..].iter().map(|s| s.source - from).collect();
    let holds: Vec<(i64, i64)> = steps
        .iter()
        .filter(|s| s.rate == 0.0)
        .map(|s| (to + s.at, to + s.end))
        .collect();
    let pace_picture = |picture: &mut Picture| {
        for &k in &splits {
            picture.split_keys(k);
        }
        picture.scale_times(&conv, &ratio);
        for &(at, until) in &holds {
            picture.hold_keys(at, until);
        }
    };
    if let Some(picture) = y.picture.as_mut() {
        pace_picture(picture);
    }
    if let Some(title) = y.title.as_mut().filter(|t| t.is_keyed()) {
        title.each_line(|line| {
            let mut picture = line.as_picture();
            pace_picture(&mut picture);
            line.move_handles(conv);
            line.take_picture(&picture);
        });
        for &k in &splits {
            title.split_keys(k);
        }
        title.scale_key_times(&conv, &ratio);
        for &(at, until) in &holds {
            title.hold_keys(at, until);
        }
    }
    if let Some(a) = y.audio.as_mut() {
        for keys in [&mut a.gain_keys, &mut a.pan_keys] {
            for &k in &splits {
                crate::keyframes::split_inside(keys, k);
            }
            *keys = crate::keyframes::scaled_by(keys, conv, &ratio);
            for &(at, until) in &holds {
                crate::keyframes::hold(keys, at, until);
            }
        }
    }
}

fn seen(x: &Clip, c: &Clip, (lo, hi): (i64, i64)) -> Option<(Clip, Run)> {
    if c.speed.is_some() {
        let speed = c.pace().rate(0);
        let (k0, k1) = shown_between(c, lo, hi)?;
        let mut y = x.clone();
        let walked = c.source_at(c.start + k0) - x.start;
        y.walk(walked);
        let first_key = y.content_at(y.start);
        (y.start, y.duration) = (c.start + k0, k1 - k0);
        let own = y.speed.take();
        y.speed = paced(c, own.as_ref(), k0);
        paced_keys(&mut y, c, k0, first_key);
        let run = if speed == 0.0 {
            Run {
                at: walked,
                of: x.duration,
                held: true,
            }
        } else {
            let of = (x.duration as f64 / speed).round() as i64;
            Run {
                at: (walked as f64 / speed).round() as i64 - y.start,
                of: if of == 0 { speed.signum() as i64 } else { of },
                held: false,
            }
        };
        return Some((y, run));
    }
    let (first, last) = (c.source_in, c.source_in + c.duration);
    let (s, e) = (lo.max(first), hi.min(last));
    if e <= s {
        return None;
    }
    let mut y = x.clone();
    y.walk(s - x.start);
    y.start = c.start + s - first;
    y.duration = e - s;
    let run = Run {
        at: s - x.start - y.start,
        of: x.duration,
        held: false,
    };
    Some((y, run))
}

pub(crate) fn shown_between(c: &Clip, a: i64, b: i64) -> Option<(i64, i64)> {
    let shows = |k: i64| (a..b).contains(&c.source_at(c.start + k));
    let k0 = (0..c.duration).find(|&k| shows(k))?;
    let k1 = (k0..c.duration).find(|&k| !shows(k)).unwrap_or(c.duration);
    Some((k0, k1))
}

pub(crate) fn paced(
    c: &Clip,
    own: Option<&crate::model::Speed>,
    k: i64,
) -> Option<crate::model::Speed> {
    if let Some(s) = c.speed.as_ref().filter(|s| s.scalar().is_none()) {
        return Some(match own {
            Some(own) => composed_over(own, c, k),
            None => crate::model::Speed {
                sections: s.sections.clone(),
                skip: c.pace().after(k).skip,
                effect: None,
            },
        });
    }
    let outer = c.pace().speed();
    if let Some(s) = own.filter(|s| s.scalar().is_none() && outer != 0.0) {
        return Some(composed(s, outer));
    }
    let speed = outer * own.and_then(crate::model::Speed::scalar).unwrap_or(1.0);
    (speed != 1.0).then(|| crate::model::Speed {
        effect: Some(crate::ops::time_effect(own.or(c.speed.as_ref()), speed).into()),
        skip: if own.is_none() {
            c.pace().after(k).skip
        } else {
            0
        },
        ..crate::model::Speed::constant(speed)
    })
}

fn composed(own: &crate::model::Speed, v: f64) -> crate::model::Speed {
    crate::model::Speed {
        sections: composed_from(own, own.skip as f64, v).into(),
        skip: 0,
        effect: None,
    }
}

fn composed_over(own: &crate::model::Speed, c: &Clip, k: i64) -> crate::model::Speed {
    let pace = c.pace();
    let on = |at: i64| own.skip as f64 + pace.exact(at) - pace.exact(k);
    let origin = position_in(&own.sections, on(k));
    let mut sections = Vec::new();
    for (a, b) in c.runs(c.start + k, c.end()) {
        let at = a - c.start;
        let v = pace.rate(at);
        let from = position_in(&own.sections, on(at)) - origin;
        if v == 0.0 {
            sections.push(Section {
                at: at - k,
                from,
                speed: 0.0,
                ease: None,
            });
            continue;
        }
        sections.extend(
            composed_from(own, on(at), v)
                .into_iter()
                .filter(|s| s.at < b - a)
                .map(|s| Section {
                    at: s.at + at - k,
                    from: s.from + from,
                    ..s
                }),
        );
    }
    crate::model::Speed {
        sections: sections.into(),
        skip: 0,
        effect: None,
    }
}

fn position_in(map: &[Section], u: f64) -> f64 {
    let s = &map[map.partition_point(|s| s.at as f64 <= u).saturating_sub(1)];
    s.from + (u - s.at as f64) * s.speed
}

fn composed_from(own: &crate::model::Speed, u0: f64, v: f64) -> Vec<Section> {
    let map = &own.sections;
    let index = |u: f64| map.partition_point(|s| s.at as f64 <= u).saturating_sub(1);
    let pos = |u: f64| position_in(map, u);
    let i0 = index(u0);
    let mut bounds = vec![(0, i0)];
    if v > 0.0 {
        for (i, s) in map.iter().enumerate().skip(i0 + 1) {
            bounds.push((((s.at as f64 - u0) / v - 1e-9).ceil() as i64, i));
        }
    } else {
        for i in (1..=i0).rev() {
            let at = ((u0 - map[i].at as f64) / -v + 1e-9).floor() as i64 + 1;
            bounds.push((at, i - 1));
        }
    }
    bounds.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 = b.1;
        }
        same
    });
    bounds
        .into_iter()
        .map(|(j, i)| Section {
            at: j,
            from: pos(u0 + j as f64 * v) - pos(u0),
            speed: map[i].speed * v,
            ease: map[i]
                .ease
                .filter(|_| v > 0.0 && j > 0)
                .map(|e| e.map(|x| x / v)),
        })
        .collect()
}

enum Layer {
    Picture(VideoPiece, Option<Ramp>),
    Smoothed(VideoPiece, Ramp, Smooth),
}

impl Layer {
    fn inside(&self, outer: &[Placed]) -> bool {
        match self {
            Layer::Picture(piece, _) => {
                let placed = piece.placed();
                placed.len() > outer.len() && placed.ends_with(outer)
            }
            Layer::Smoothed(..) => false,
        }
    }
}

fn hide_inside(outer: &[Placed], stack: &mut Vec<Layer>) {
    match outer.iter().position(|p| !p.keeps_cover()) {
        Some(n) => stack.retain(|l| !l.inside(&outer[n..])),
        None => stack.clear(),
    }
}

#[derive(Default)]
struct Drawn {
    flat: Vec<usize>,
    hides: Option<Vec<Placed>>,
    layers: Vec<Layer>,
}

fn around(piece: &VideoPiece) -> Vec<Placed> {
    piece.placed().get(1..).unwrap_or_default().to_vec()
}

fn uncovered(drawn: Vec<(&VideoLane, Drawn)>) -> Vec<Layer> {
    let flat: Vec<usize> = drawn.iter().flat_map(|(_, d)| d.flat.clone()).collect();
    let mut stack = Vec::new();
    for (lane, d) in drawn {
        if lane.drawn_flat(&flat) {
            continue;
        }
        if let Some(outer) = d.hides {
            hide_inside(&outer, &mut stack);
        }
        stack.extend(d.layers);
    }
    stack
}

fn middle((start, end): (i64, i64)) -> i64 {
    start + (end - start) / 2
}

pub fn flatten(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    flatten_lanes(p, a, b).map(|(plan, _)| plan)
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneTrack {
    pub track: String,
    pub volume_db: f64,
}

pub fn flatten_lanes(p: &Project, a: i64, b: i64) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    colored(p, a, b, false)
}

pub fn flatten_lanes_in_colors(
    p: &Project,
    a: i64,
    b: i64,
    colors: TimelineSpace,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    let (mut plan, lanes) = plan_lanes(p, a, b, false)?;
    plan.colors = colors;
    Ok((plan, lanes))
}

pub fn flatten_led(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    colored(p, a, b, true).map(|(plan, _)| plan)
}

pub fn flatten_video(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    let mut plan = flatten_video_in_colors(p, a, b, TimelineSpace::Sdr)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end()) => colors_in(p, &plan.video),
        _ => timeline_colors(p),
    };
    Ok(plan)
}

pub fn flatten_video_in_colors(
    p: &Project,
    a: i64,
    b: i64,
    colors: TimelineSpace,
) -> Result<RenderPlan> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p, within| {
        let s = &p.flat_settings();
        let video = planned_video(p, within, (a, b))?;
        let timeline_grade = p.timeline_grade().cloned().map(|mut g| {
            resolve_grade_follows(p, &mut g, (a, b), a, None);
            g
        });
        Ok(RenderPlan {
            fps: s.fps,
            width: s.width,
            height: s.height,
            sample_rate: s.sample_rate,
            channels: s.channels,
            frames: b - a,
            video,
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: p.monitor(),
            range: (a, b),
            lead: 0,
            name: "timeline".into(),
            colors,
            output_colors: output_colors(p),
            resize_filter: p.resize_filter(),
            output_lut: s.output_lut.clone(),
            timeline_grade,
            fields: false,
        })
    })
}

pub fn video_span(p: &Project, a: i64, b: i64) -> Result<Vec<VideoPiece>> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p, within| planned_video(p, within, (a, b)))
}

pub fn patch_video(
    video: &[VideoPiece],
    (lo, hi): (i64, i64),
    replacement: Vec<VideoPiece>,
) -> Vec<VideoPiece> {
    let mut out = Vec::with_capacity(video.len() + replacement.len());
    let mut replacement = Some(replacement);
    let mut pos = 0i64;
    let mut tail_merged = false;
    for piece in video {
        let len = piece.frames();
        let end = pos + len;
        if end <= lo {
            out.push(piece.clone());
        } else if pos >= hi {
            if let Some(rep) = replacement.take() {
                for r in rep {
                    push_video(&mut out, r);
                }
            }
            if !tail_merged {
                push_video(&mut out, piece.clone());
                tail_merged = true;
            } else {
                out.push(piece.clone());
            }
        } else {
            if pos < lo {
                push_video(&mut out, piece.part(0, lo - pos));
            }
            if let Some(rep) = replacement.take() {
                for r in rep {
                    push_video(&mut out, r);
                }
            }
            if end > hi {
                push_video(&mut out, piece.part(hi - pos, end - hi));
                tail_merged = true;
            }
        }
        pos = end;
    }
    if let Some(rep) = replacement {
        for r in rep {
            push_video(&mut out, r);
        }
    }
    out
}

fn colored(p: &Project, a: i64, b: i64, led: bool) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    let (mut plan, lanes) = plan_lanes(p, a, b, led)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end()) => colors_in(p, &plan.video),
        _ => timeline_colors(p),
    };
    Ok((plan, lanes))
}

fn lead_of(strips: &[Strip], buses: &[BusMix], fps: Rational) -> i64 {
    let secs = strips
        .iter()
        .flat_map(|s| &s.inserts)
        .chain(buses.iter().flat_map(|b| &b.inserts))
        .map(crate::ops::inserts::memory_secs)
        .fold(0.0, f64::max);
    (secs * fps.as_f64()).ceil() as i64
}

fn with_prepared<T>(
    p: &Project,
    f: impl FnOnce(&Project, Option<&Within>) -> Result<T>,
) -> Result<T> {
    let lowered = crate::ops::nested::lowered(p);
    let p = lowered.as_ref().unwrap_or(p);
    let flat = crate::ops::layers::flattened(p);
    let p = flat.as_ref().unwrap_or(p);
    let offline = offline(p);
    let p = offline.as_ref().unwrap_or(p);
    let grouped = grouped(p);
    let p = grouped.as_ref().unwrap_or(p);
    let expanded = expanded(p);
    let (p, within) = match &expanded {
        Some((q, w)) => (q, Some(w)),
        None => (p, None),
    };
    f(p, within)
}

fn plan_lanes(p: &Project, a: i64, b: i64, led: bool) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p, within| {
        let s = &p.flat_settings();
        let video = planned_video(p, within, (a, b))?;
        let (mut audio, mut lanes, mut strips) = planned_audio(p, within, (a, b))?;
        let mut buses = planned_buses(p, within, (a, b))?;
        let lead = match led {
            true => lead_of(&strips, &buses, s.fps).min(a),
            false => 0,
        };
        if lead > 0 {
            (audio, lanes, strips) = planned_audio(p, within, (a - lead, b))?;
            buses = planned_buses(p, within, (a - lead, b))?;
        }
        let bus = match p.monitor_track() {
            Some(id) => {
                let idx = buses.len();
                let format = p.track(id).map_or(TrackFormat::Stereo, |t| t.format);
                buses.push(BusMix {
                    id: id.to_string(),
                    format,
                    gain_db: 0.0,
                    silent: false,
                    outputs: Vec::new(),
                    pan: 0.0,
                    inserts: Vec::new(),
                    effects_order: Default::default(),
                    dynamics: None,
                    key: None,
                    key_bus: None,
                });
                idx
            }
            None => p.monitor(),
        };
        let ducking = crate::duck::planned(p, &lanes, a - lead, b);
        let timeline_grade = p.timeline_grade().cloned().map(|mut g| {
            resolve_grade_follows(p, &mut g, (a, b), a, None);
            g
        });
        let plan = RenderPlan {
            fps: s.fps,
            width: s.width,
            height: s.height,
            sample_rate: s.sample_rate,
            channels: s.channels,
            frames: b - a,
            video,
            audio,
            ducking,
            strips,
            buses,
            bus,
            range: (a, b),
            lead,
            name: "timeline".into(),
            colors: TimelineSpace::Sdr,
            output_colors: output_colors(p),
            resize_filter: p.resize_filter(),
            output_lut: s.output_lut.clone(),
            timeline_grade,
            fields: false,
        };
        Ok((plan, lanes))
    })
}

struct VideoLane<'a> {
    track: &'a Track,
    inner: Option<&'a Inner>,
    played: Vec<transitions::Playing<'a>>,
}

impl VideoLane<'_> {
    fn window(&self) -> Shown {
        self.inner.map_or(EVERY_FRAME, |i| i.shown)
    }

    fn drawn_flat(&self, flat: &[usize]) -> bool {
        self.inner.is_some_and(|i| {
            i.nests
                .iter()
                .flat_map(|n| &n.outer)
                .any(|a| flat.contains(&a.opened))
        })
    }
}

fn planned_video(
    p: &Project,
    within: Option<&Within>,
    (a, b): (i64, i64),
) -> Result<Vec<VideoPiece>> {
    let lanes: Vec<VideoLane> = p
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == TrackKind::Video)
        .map(|(i, t)| VideoLane {
            track: t,
            inner: within.and_then(|w| w.get(i)),
            played: transitions::playing(p, t, transitions::mixes),
        })
        .collect();
    let plan = VideoPlan { p, pool: p.pool() };
    let mut video = Vec::new();
    for w in cuts_of(p, &lanes, (a, b)).windows(2) {
        let (x, y) = (w[0], w[1]);
        let mut drawn = Vec::new();
        for lane in &lanes {
            let window = lane.window();
            if x < window.from || x >= window.to {
                continue;
            }
            let span = Span {
                plan: &plan,
                lane,
                x,
                y,
                now: window.held.unwrap_or(x),
                held: window.held.is_some(),
            };
            drawn.push((lane, span.pictures()?));
        }
        push_video(&mut video, piece_of(uncovered(drawn), y - x));
    }
    Ok(video)
}

fn cuts_of(p: &Project, lanes: &[VideoLane], (a, b): (i64, i64)) -> Vec<i64> {
    let mut cuts = vec![a, b];
    for lane in lanes {
        let (t, inner) = (lane.track, lane.inner);
        let shown = lane.window();
        let (from, to) = (a.max(shown.from), b.min(shown.to));
        if to <= from {
            continue;
        }
        cuts.extend([from, to]);
        for c in t
            .clips
            .iter()
            .filter(|c| c.end() > from && c.start < to && visible(t, c))
        {
            cuts.push(c.start.max(from));
            cuts.push(c.end().min(to));
            for (s, _) in c.runs(c.start.max(from), c.end().min(to)) {
                cuts.push(s);
            }
        }
        for d in &lane.played {
            cuts.extend([d.frames.0, d.frames.1].map(|f| f.clamp(from, to)));
            if transitions::dip_of(d.transition).is_some() {
                cuts.push(middle(d.frames).clamp(from, to));
            }
            if let Some(c) = d.before.or(d.after).map(|c| whole(nest_in(inner, t, c), c)) {
                cuts.extend(
                    ((from + 1).max(d.frames.0 + 1)..to.min(d.frames.1)).filter(|&f| {
                        p.clip_compound(c).is_some() && mode_at(p, c, f) != mode_at(p, c, f - 1)
                    }),
                );
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

fn covers(piece: &VideoPiece) -> bool {
    piece.placed().is_empty()
        && !matches!(
            piece,
            VideoPiece::Flat { .. } | VideoPiece::Adjustment { .. }
        )
}

fn piece_of(stack: Vec<Layer>, frames: i64) -> VideoPiece {
    let mut piece = VideoPiece::black(frames);
    for layer in stack {
        piece = match layer {
            Layer::Picture(shown, None) if covers(&shown) => shown,
            Layer::Picture(shown, ramp) => piece.with_over(Over {
                piece: shown,
                ramp,
                smooth: None,
            }),
            Layer::Smoothed(shown, ramp, smooth) => piece.with_over(Over {
                piece: shown,
                ramp: Some(ramp),
                smooth: Some(smooth),
            }),
        };
    }
    piece
}

struct VideoPlan<'a> {
    p: &'a Project,
    pool: HashMap<&'a str, &'a Media>,
}

impl VideoPlan<'_> {
    fn fills(&self, c: &Clip) -> bool {
        let (pool, s) = (&self.pool, &self.p.flat_settings());
        let media = pool.get(c.media.as_str());
        c.picture.as_deref().is_none_or(Picture::is_usual)
            && media.is_none_or(|m| self.mapped(c, m).is_none())
            && (c.draws() || media.is_some_and(|m| crate::place::fills(m, (s.width, s.height))))
    }

    fn mapped(&self, c: &Clip, m: &Media) -> Option<[f64; 2]> {
        let v = m.info.video.as_ref()?;
        let own = c
            .picture
            .as_ref()
            .map_or(ClipScaling::Project, |x| x.scaling);
        let frame = (self.p.width(), self.p.height());
        crate::place::map_of(v, own.or(self.p.scaling()), frame)
    }

    fn finish_placed(&self, c: &Clip, placed: &mut [Placed], span: (i64, i64)) {
        if let Some(own) = placed.first_mut().filter(|o| o.clip == c.id) {
            attach_follows(self.p, c, own, span);
        }
    }

    fn picture(&self, c: &Clip, (nest, crossed): Nesting, x: i64, y: i64) -> Result<VideoPiece> {
        if c.adjustment {
            let mut placed = placed_of(c, nest, false, crossed, x);
            self.finish_placed(c, &mut placed, (x, y));
            return Ok(VideoPiece::Adjustment {
                frames: y - x,
                placed,
                excluded: false,
            });
        }
        let (pool, s) = (&self.pool, &self.p.flat_settings());
        let fills = self.fills(c);
        if let Some(title) = &c.title {
            let keyed = title.is_keyed() || title.moves();
            let run = nest.and_then(|n| n.run).filter(|r| r.held).unwrap_or(Run {
                at: x - c.start,
                of: c.duration,
                held: false,
            });
            let still = Run {
                at: 0,
                of: 0,
                held: false,
            };
            let shown = ShownTitle {
                title: title.clone(),
                run: if keyed { run } else { still },
                source_in: if keyed { c.source_in } else { 0 },
            };
            let mut placed = placed_of(c, nest, fills, crossed, x);
            self.finish_placed(c, &mut placed, (x, y));
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture: Generated::Title(Box::new(shown)),
                placed,
                excluded: false,
            });
        }
        let drawn = c.generator.as_ref();
        if let Some(picture) = drawn.and_then(|g| Generated::of(g, c.content_at(x))) {
            let mut placed = placed_of(c, nest, fills, crossed, x);
            self.finish_placed(c, &mut placed, (x, y));
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture,
                placed,
                excluded: false,
            });
        }
        let m = found(pool.get(c.media.as_str()).copied(), &c.media)?;
        if m.removed {
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture: Generated::Offline,
                placed: placed_of(c, nest, true, crossed, x),
                excluded: false,
            });
        }
        let (path, origin) = origin_of(m);
        let mut placed = placed_of(c, nest, fills, crossed, x);
        if let Some(own) = placed.first_mut().filter(|o| o.clip == c.id) {
            own.clock = FileClock::of(self.p, c);
            own.mapped = self.mapped(c, m);
            let grade = c.picture.as_ref().and_then(|p| p.grade.as_ref());
            own.mattes = mattes_of(self.p, grade);
            attach_follows(self.p, c, own, (x, y));
        }
        Ok(VideoPiece::Source {
            media: c.media.clone(),
            path,
            origin,
            source_frame: c.source_at(x),
            phase: c.phase,
            per_frame: per_frame(m, self.p.settings.fps, s.fps),
            frames: y - x,
            image: image_of(m),
            pace: c.pace().after(x - c.start),
            color_space: m.color_space,
            alpha_mode: m.alpha_mode,
            upscale: upscale_of(m.upscale, s),
            retime: retime_of(c, x, m, s),
            placed,
            cache: c.render_cache,
            excluded: false,
            made: None,
            input_lut: m.input_lut.clone().or_else(|| s.input_lut.clone()),
            camera_raw: raw_for(&s.camera_raw, c.camera_raw.as_ref(), m),
        })
    }
}

struct Span<'a> {
    plan: &'a VideoPlan<'a>,
    lane: &'a VideoLane<'a>,
    x: i64,
    y: i64,
    now: i64,
    held: bool,
}

impl<'a> Span<'a> {
    fn nest_of(&self, c: &Clip) -> Option<&'a Nest> {
        nest_in(self.lane.inner, self.lane.track, c)
    }

    fn playing(&self) -> Option<&'a transitions::Playing<'a>> {
        self.lane
            .played
            .iter()
            .find(|d| d.frames.0 <= self.now && self.now < d.frames.1)
    }

    fn laid(&self, c: &Clip, nest: Option<&Nest>, crossed: &[Placed]) -> Result<VideoPiece> {
        let mut piece = self.plan.picture(c, (nest, crossed), self.x, self.y)?;
        if let VideoPiece::Source { excluded: e, .. }
        | VideoPiece::Generated { excluded: e, .. }
        | VideoPiece::Adjustment { excluded: e, .. } = &mut piece
        {
            *e = !self.lane.track.render_cache;
        }
        Ok(piece)
    }

    fn ramp_of(&self, d: &transitions::Playing, falling: bool) -> Ramp {
        Edge::of(self.plan.p, d, falling, (None, (self.now, self.now), false))
            .ramp(self.now, self.held)
    }

    fn sided(&self, d: &transitions::Playing, falling: bool) -> (Option<Ramp>, Vec<Placed>) {
        let (x, now) = (self.x, self.now);
        let nest_of = |c| self.nest_of(c);
        let side = d.before.or(d.after).map(|c| whole(nest_of(c), c));
        let inside = d
            .before
            .or(d.after)
            .and_then(nest_of)
            .is_some_and(|n| !n.outer.is_empty());
        let edge = Edge::of(self.plan.p, d, falling, (side, (now, now + 1), inside));
        let ramp = edge.ramp(now, self.held);
        match (edge.crossed(x, ramp), ramp.moved) {
            (Some(across), true) => {
                let own = Placed {
                    picture: Picture::default(),
                    mapped: None,
                    ramp: Some(ramp),
                    crossing: false,
                    moving: None,
                    clock: Default::default(),
                    ..across.clone()
                };
                (None, vec![own, across])
            }
            (crossed, _) => (Some(ramp), crossed.into_iter().collect()),
        }
    }

    fn flat(
        &self,
        c: &Clip,
        whole: &Clip,
        (at, mode): (i64, SmoothMode),
    ) -> Result<Option<VideoPiece>> {
        let (p, t, (x, y)) = (self.plan.p, self.lane.track, (self.x, self.y));
        let excluded = !t.render_cache;
        if !t.video_enabled {
            return Ok(None);
        }
        let (a, b) = match (self.held, mode) {
            (true, _) => (self.now, self.now + 1),
            (false, SmoothMode::Faster) => (at, at + 1),
            (false, _) => (x, y),
        };
        let bare = without_mode(whole);
        let drawn = bare.as_ref().unwrap_or(whole);
        let pieces = flat_pieces(p, t, drawn, (a.max(0), b.max(1)))?;
        Ok(Some(VideoPiece::Flat {
            frames: y - x,
            pieces,
            skip: 0,
            placed: self.outer_of(c),
            excluded,
        }))
    }

    fn outer_of(&self, c: &Clip) -> Vec<Placed> {
        let bare = Clip {
            picture: None,
            ..c.clone()
        };
        placed_of(&bare, self.nest_of(c), true, &[], self.x)
    }

    fn smoothed(
        &self,
        d: &transitions::Playing,
    ) -> Result<Option<(VideoPiece, VideoPiece, Smooth)>> {
        let (p, t, x) = (self.plan.p, self.lane.track, self.x);
        let shows = |c: &&Clip| visible(t, c);
        let fills = |c: &Clip| self.plan.fills(c);
        let Some((smooth, mode)) = Smooth::of(p, d) else {
            return Ok(None);
        };
        let side = |c: &Clip, at: i64| -> Result<Option<VideoPiece>> {
            let nest = self.nest_of(c);
            if let Some(whole) = nest.and_then(|n| n.flat.as_deref()) {
                return self.flat(c, whole, (at, mode));
            }
            if !shows(&c) {
                return Ok(None);
            }
            let bare = without_mode(c);
            let drawn = bare.as_ref().unwrap_or(c);
            let mut piece = self.laid(drawn, nest, &[])?;
            let moved = |p: &Placed| !fills(drawn) || !p.picture.is_usual();
            let backward = mode != SmoothMode::Faster && c.pace().speed() < 0.0;
            if backward || piece.placed().first().is_some_and(moved) {
                let mut wide = widened(c, d.frames);
                wide.retime = ClipRetime::Nearest;
                return self.flat(c, &wide, (at, mode));
            }
            match &mut piece {
                VideoPiece::Source {
                    source_frame,
                    pace,
                    retime,
                    ..
                } => {
                    *retime = Retime::Nearest;
                    if mode == SmoothMode::Faster {
                        *source_frame = c.source_at(at);
                        *pace = Pace::of(0.0, 0);
                    }
                }
                VideoPiece::Generated { picture, .. } => {
                    if mode == SmoothMode::Faster {
                        *picture = picture.after(at - x).held();
                    }
                }
                _ => return Ok(None),
            }
            Ok(Some(piece))
        };
        let gap = || VideoPiece::Flat {
            frames: self.y - x,
            pieces: vec![VideoPiece::black(self.y - x)].into(),
            skip: 0,
            placed: d
                .before
                .or(d.after)
                .map_or_else(Vec::new, |c| self.outer_of(c)),
            excluded: false,
        };
        let either = |c: Option<&Clip>, at: i64| match c {
            Some(c) => side(c, at),
            None => Ok(Some(gap())),
        };
        Ok(
            match (
                either(d.before, d.frames.0)?,
                either(d.after, d.frames.1 - 1)?,
            ) {
                (Some(f), Some(g)) => Some((f, g, smooth)),
                _ => None,
            },
        )
    }

    fn pictures(&self) -> Result<Drawn> {
        let Some(d) = self.playing() else {
            return self.plain();
        };
        match self.smoothed(d)? {
            Some(sides) => Ok(self.smooth_cut(d, sides)),
            None => self.crossing(d),
        }
    }

    fn smooth_cut(
        &self,
        d: &transitions::Playing,
        (f, g, smooth): (VideoPiece, VideoPiece, Smooth),
    ) -> Drawn {
        let ramp = self.ramp_of(d, false);
        let flat = [d.before, d.after]
            .into_iter()
            .flatten()
            .filter_map(|c| self.nest_of(c).filter(|n| n.flat.is_some()))
            .map(|n| n.opened)
            .collect();
        let smooth = Smooth {
            clear: [&f, &g]
                .iter()
                .any(|p| matches!(p, VideoPiece::Flat { .. })),
            ..smooth
        };
        let keeps_below = smooth.mode.is_some() || smooth.clear;
        Drawn {
            flat,
            hides: (!keeps_below).then(|| around(&f)),
            layers: vec![
                Layer::Picture(f, keeps_below.then(|| self.ramp_of(d, true))),
                Layer::Smoothed(g, ramp, smooth),
            ],
        }
    }

    fn crossing(&self, d: &transitions::Playing) -> Result<Drawn> {
        let (t, (x, y), now) = (self.lane.track, (self.x, self.y), self.now);
        let shows = |c: &&Clip| visible(t, c);
        let fills = |c: &Clip| self.plan.fills(c);
        let excluded = !t.render_cache;
        let sides = sides_at(d, now);
        let fill = sides
            .iter()
            .all(|(c, _)| c.filter(shows).is_some_and(fills));
        let mut moded = false;
        let mut layers = Vec::new();
        for (c, falling) in sides {
            let Some(c) = c.filter(shows) else {
                continue;
            };
            let (ramp, chain) = self.sided(d, falling);
            moded |= chain.iter().any(|c| c.picture.composite_mode.is_some());
            let matte = c.picture.as_ref().is_some_and(|p| p.mode().is_matte());
            let bare = without_mode(c).filter(|_| !chain.is_empty() || matte);
            let drawn = bare.as_ref().unwrap_or(c);
            layers.push(Layer::Picture(
                self.laid(drawn, self.nest_of(c), &chain)?,
                ramp,
            ));
        }
        let outer = outer_at(d.before.or(d.after).and_then(|c| self.nest_of(c)), x);
        if let Some(color) = transitions::dip_of(d.transition) {
            let falling = now < middle(d.frames);
            let (ramp, chain) = self.sided(d, falling);
            let own = chain.first().map(|c| Placed {
                picture: Picture::default(),
                mapped: None,
                crossing: false,
                moving: None,
                clock: Default::default(),
                ..c.clone()
            });
            let piece = VideoPiece::Generated {
                frames: y - x,
                picture: Generated::SolidColor { color },
                placed: own.into_iter().chain(chain).chain(outer.clone()).collect(),
                excluded,
            };
            let ramp = ramp.map(|r| Ramp {
                falling: !falling,
                ..r
            });
            layers.push(Layer::Picture(piece, ramp));
        }
        Ok(Drawn {
            hides: (fill && !moded).then_some(outer),
            layers,
            ..Drawn::default()
        })
    }

    fn plain(&self) -> Result<Drawn> {
        let (t, now) = (self.lane.track, self.now);
        let covering = t.clip_covering(now).map(|ci| &t.clips[ci]);
        let Some(c) = covering.filter(|c| visible(t, c)) else {
            return Ok(Drawn::default());
        };
        let piece = self.laid(c, self.nest_of(c), &[])?;
        Ok(Drawn {
            hides: self.plan.fills(c).then(|| around(&piece)),
            layers: vec![Layer::Picture(piece, None)],
            ..Drawn::default()
        })
    }
}

fn under_fades(over: &[Clip], c: &Clip, fps: Rational, rate: u32) -> Vec<(i64, i64, bool, Curve)> {
    let (x, y) = (
        fps.frame_to_sample(c.start, rate),
        fps.frame_to_sample(c.end(), rate),
    );
    (over.iter().enumerate())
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
    within: Option<&Within>,
    ti: usize,
    faders: &[usize],
    span: (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let mut out = row_lanes(p, within, ti, None, faders, span)?;
    for k in 0..p.tracks[ti].layers.len() {
        out.extend(row_lanes(p, within, ti, Some(k), faders, span)?);
    }
    Ok(out)
}

fn row_lanes(
    p: &Project,
    within: Option<&Within>,
    ti: usize,
    layer: Option<usize>,
    faders: &[usize],
    (a, b): (i64, i64),
) -> Result<Vec<Vec<AudioPiece>>> {
    let pool = p.pool();
    let s = &p.flat_settings();
    let sample = |t: i64| s.fps.frame_to_sample(t - a, s.sample_rate);
    let track = &p.tracks[ti];
    let (clips, over): (&[Clip], &[Clip]) = match layer {
        None => (&track.clips, &[]),
        Some(k) => (&track.layers[k], &track.clips),
    };
    let held = within.and_then(|w| w.get(ti));
    let silent_fader = faders.iter().any(|&i| p.fader_silent(&p.tracks[i]));
    let window = held.map_or(EVERY_FRAME, |i| i.shown);
    let around = held.map_or(&[][..], |i| i.fades.as_slice());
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
        if c.audio.is_none() {
            continue;
        }
        let (ra, rb) = (c.start, c.end());
        let (into, out_of) = (fade_of(c, true), fade_of(c, false));
        if into.is_some_and(|f| f.before.is_some()) {
            on = 1 - on;
        }
        let start = into.map_or(ra, |f| f.frames.0);
        let end = out_of.map_or(rb, |f| f.frames.1);
        let head = into.map_or(start, |f| f.frames.1).min(end);
        let tail = out_of.map_or(end, |f| f.frames.0).max(head);
        let abs = |t: i64| s.fps.frame_to_sample(t, s.sample_rate);
        let fade = |f: Option<&transitions::Playing>, x: i64, falling: bool| {
            f.map(|f| Fade {
                at: abs(a) + sample(x) - abs(f.frames.0),
                of: abs(f.frames.1) - abs(f.frames.0),
                falling,
                curve: transitions::cross_fade(f.transition).expect("plays"),
            })
        };
        let mut own = clip_fades(c, s.fps, s.sample_rate);
        own.extend(under_fades(over, c, s.fps, s.sample_rate));
        let mut opening = true;
        let (lane, t) = &mut two[on];
        for (x, y, f, falling) in [
            (start, head, into, false),
            (head, tail, None, false),
            (tail, end, out_of, true),
        ] {
            let (x, y) = (x.max(a).max(window.from), y.min(b).min(window.to));
            if y <= x {
                continue;
            }
            push_audio(
                lane,
                AudioPiece::Silence {
                    samples: sample(x) - sample(*t),
                },
            );
            let audio = c.audio.as_ref().expect("has audio");
            if audio.muted {
                push_audio(
                    lane,
                    AudioPiece::Silence {
                        samples: sample(y) - sample(x),
                    },
                );
            } else {
                let m = found(pool.get(c.media.as_str()).copied(), &c.media)?;
                let heard = c.heard();
                let dry = match &heard {
                    std::borrow::Cow::Owned(h) => h.start + p.media_limit(m) - h.source_in,
                    std::borrow::Cow::Borrowed(_) => i64::MAX,
                };
                for (x, y) in split_at_fades(heard.runs(x, y.min(dry).max(x)), around) {
                    let mut piece = source_audio(
                        p,
                        &heard,
                        m,
                        track.format,
                        (x, c.content_at(c.start)),
                        sample(y) - sample(x),
                    );
                    if let AudioPiece::Source {
                        silent,
                        joined,
                        opens,
                        fade: f2,
                        edges,
                        isolation,
                        ..
                    } = &mut piece
                    {
                        *silent = silent_fader;
                        *joined =
                            x > start.max(a) && heard.pace().steady(x - 1 - c.start) == Some(1);
                        *opens = opening;
                        *f2 = fade(f, x, falling).map(Box::new);
                        *edges = around
                            .iter()
                            .filter(|f| f.frames.0 <= x && x < f.frames.1)
                            .map(|f| Fade {
                                at: abs(a) + sample(x) - abs(f.frames.0),
                                of: abs(f.frames.1) - abs(f.frames.0),
                                falling: f.falling,
                                curve: f.curve,
                            })
                            .chain(own.iter().map(|&(from, of, falling, curve)| Fade {
                                at: abs(a) + sample(x) - from,
                                of,
                                falling,
                                curve,
                            }))
                            .collect();
                        *isolation = audio
                            .voice_isolation
                            .or(track.voice_isolation)
                            .and_then(|v| v.heard());
                    }
                    opening &= piece.samples() <= 0;
                    push_audio(lane, piece);
                }
                if y > dry {
                    push_audio(
                        lane,
                        AudioPiece::Silence {
                            samples: sample(y) - sample(x.max(dry)),
                        },
                    );
                }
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
        if lane
            .iter()
            .any(|piece| matches!(piece, AudioPiece::Source { .. }))
        {
            out.push(lane);
        }
    }
    Ok(out)
}

fn planned_audio(p: &Project, within: Option<&Within>, span: (i64, i64)) -> Result<PlannedAudio> {
    let any_solo = p.any_solo();
    let routed = p.compound_path.is_empty();
    let quiet = |i: usize| within.and_then(|w| w.get(i)).is_some_and(|n| n.quiet);
    let mut audio = Vec::new();
    let mut lanes = Vec::new();
    let mut strips = Vec::new();
    let mut strip_of = vec![None; p.tracks.len()];
    for (ti, track) in p.tracks.iter().enumerate() {
        if track.every_clip().all(|c| c.audio.is_none()) {
            continue;
        }
        let chain = hosts(within, ti);
        let (below, top) = chain.split_at(chain.len() - 1);
        let root = &p.tracks[top[0]];
        let cued = routed && root.sends.iter().any(|s| s.pre && s.heard());
        if !p.in_mix(track, any_solo) && !(cued && !below.iter().any(|&i| quiet(i))) {
            continue;
        }
        let monitored = routed && p.monitor_track() == Some(root.id.as_str());
        if routed && !monitored && root.outputs.is_empty() && !root.sends.iter().any(BusSend::heard)
        {
            continue;
        }
        let faders = if cued { below } else { &chain[..] };
        let first_lane = audio.len();
        for lane in track_lanes(p, within, ti, faders, span)? {
            audio.push(lane);
            lanes.push(LaneTrack {
                track: root.id.clone(),
                volume_db: p.fader_db(root),
            });
        }
        if audio.len() > first_lane {
            let b = strip_for(p, within, (ti, true), &mut strips, &mut strip_of);
            strips[b].lanes.extend(first_lane..audio.len());
        }
    }
    for b in strip_of.iter().flatten().copied() {
        let source = strips[b]
            .dynamics
            .as_ref()
            .filter(|d| d.compressor.on)
            .and_then(|d| d.sidechain.source())
            .map(str::to_string);
        if let Some(source) = source
            && strips[b].key.is_none()
        {
            strips[b].key = Some(sidechain_of(p, within, &source, span)?);
        }
    }
    let buses = p.buses();
    for (ti, b) in strip_of.iter().enumerate() {
        if let Some(b) = *b
            && strips[b].into.is_none()
        {
            let t = &p.tracks[ti];
            let live = p.in_mix(t, any_solo);
            strips[b].muted = !live;
            automated(p, t, &mut strips[b], span.0);
            let monitored = routed && p.monitor_track() == Some(t.id.as_str());
            strips[b].outputs = match routed {
                true => {
                    let mut outs: Vec<usize> = (t.outputs.iter())
                        .filter(|_| live)
                        .filter_map(|o| crate::model::Bus::position(&buses, o))
                        .collect();
                    if monitored && live {
                        outs.push(buses.len());
                    }
                    outs
                }
                false => vec![0],
            };
            strips[b].sends = (t.sends.iter())
                .filter(|s| routed && s.heard() && (live || s.pre))
                .filter_map(|s| {
                    Some(StripSend {
                        bus: crate::model::Bus::position(&buses, &s.bus)?,
                        gain_db: s.level_db,
                        pan: (t.format == TrackFormat::Mono).then_some(s.pan),
                        pre: s.pre,
                    })
                })
                .collect();
        }
    }
    Ok((audio, lanes, strips))
}

fn automated(p: &Project, t: &Track, strip: &mut Strip, from: i64) {
    let s = p.flat_settings();
    let sample = |f: i64| s.fps.frame_to_sample(f - from, s.sample_rate);
    use crate::automation::{Curve, Param};
    let auto = p.followed(t);
    let curve = |param: Param| Curve::of(auto.points(param), param.ramp(), sample);
    if !auto.fader.is_empty() {
        strip.gain_db = p.vca_level(t.vca.as_deref()).volume_db;
        strip.fader = curve(Param::Fader);
    }
    strip.pan_curve = curve(Param::Pan).filter(|_| t.pan_on);
    strip.mute = curve(Param::Mute);
}

fn planned_buses(p: &Project, within: Option<&Within>, span: (i64, i64)) -> Result<Vec<BusMix>> {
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
                None => (Some(sidechain_of(p, within, src, span)?), None),
            },
            None => (None, None),
        };
        out.push(BusMix {
            id: b.id(),
            format: b.format,
            gain_db: p.bus_db(b),
            silent: !p.bus_heard(b),
            outputs: (b.outputs.iter())
                .filter_map(|o| crate::model::Bus::position(&buses, o))
                .collect(),
            pan: b.pan,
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

fn sidechain_of(
    p: &Project,
    within: Option<&Within>,
    source: &str,
    span: (i64, i64),
) -> Result<SidechainMix> {
    let Some(si) = p.track_index(source) else {
        return Ok(SidechainMix::of_lanes(Vec::new()));
    };
    let mut key = SidechainMix {
        audio: Vec::new(),
        strips: Vec::new(),
        ducking: Vec::new(),
    };
    let mut strip_of = vec![None; p.tracks.len()];
    let own = strip_for(p, None, (si, false), &mut key.strips, &mut strip_of);
    key.strips[own].pan = 0.0;
    key.strips[own].law = PanLaw::Stereo;
    key.strips[own].gain_db = 0.0;
    let quiet = |i: usize| within.and_then(|w| w.get(i)).is_some_and(|n| n.quiet);
    for ti in 0..p.tracks.len() {
        let chain = hosts(within, ti);
        let Some(at) = chain.iter().position(|&i| i == si) else {
            continue;
        };
        let below = &chain[..at];
        if below.iter().any(|&i| quiet(i)) {
            continue;
        }
        let first = key.audio.len();
        key.audio.extend(track_lanes(p, within, ti, below, span)?);
        if key.audio.len() > first {
            let b = strip_for(p, within, (ti, false), &mut key.strips, &mut strip_of);
            key.strips[b].lanes.extend(first..key.audio.len());
        }
    }
    let lanes = vec![
        LaneTrack {
            track: source.to_string(),
            volume_db: 0.0,
        };
        key.audio.len()
    ];
    key.ducking = crate::duck::planned(p, &lanes, span.0, span.1);
    Ok(key)
}

fn hosts(within: Option<&Within>, ti: usize) -> Vec<usize> {
    let mut chain = vec![ti];
    while let Some(h) = within
        .and_then(|w| w.get(*chain.last().expect("one at least")))
        .and_then(|i| i.host)
    {
        chain.push(h);
    }
    chain
}

fn strip_for(
    p: &Project,
    within: Option<&Within>,
    (ti, own): (usize, bool),
    strips: &mut Vec<Strip>,
    strip_of: &mut [Option<usize>],
) -> usize {
    if let Some(b) = strip_of[ti] {
        return b;
    }
    let into = within
        .and_then(|w| w.get(ti))
        .and_then(|i| i.host)
        .map(|h| strip_for(p, within, (h, own), strips, strip_of));
    let t = &p.tracks[ti];
    strips.push(Strip {
        track: own.then(|| t.id.clone()),
        lanes: Vec::new(),
        into,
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
        key: None,
        equalizer: t.equalizer.clone().filter(|e| e.heard()),
        effects_order: t.effects_order,
        trim_db: t.trim_db,
        polarity: t.polarity,
        pan: t.heard_pan(),
        law: PanLaw::of(t.format),
        gain_db: p.fader_db(t),
        format: own.then_some(t.format),
        outputs: Vec::new(),
        sends: Vec::new(),
        muted: false,
        fader: None,
        pan_curve: None,
        mute: None,
        adc: t.adc,
    });
    strip_of[ti] = Some(strips.len() - 1);
    strips.len() - 1
}

fn played(
    m: &Media,
    c: &Clip,
    audio: &crate::model::ClipAudio,
    format: TrackFormat,
) -> Option<Box<Heard>> {
    let mut channels = m.info.heard(audio);
    if !c.sound_channels.is_empty() {
        let cap = format.channels() as u32;
        let (chs, slots): (Vec<u32>, Vec<u32>) = channels
            .into_iter()
            .zip(c.sound_channels.iter().copied())
            .filter(|&(_, slot)| slot < cap)
            .unzip();
        return Some(Box::new(Heard {
            channels: chs,
            format,
            slots,
        }));
    }
    channels.truncate(format.channels());
    let all = u32::from(m.info.stream_channels(audio.stream).max(1));
    let whole = channels.len() <= 2 && channels == (0..all).collect::<Vec<_>>();
    (!whole || !format.spreads_mono()).then(|| {
        Box::new(Heard {
            channels,
            format,
            slots: Vec::new(),
        })
    })
}

fn source_audio(
    p: &Project,
    c: &Clip,
    m: &Media,
    format: TrackFormat,
    (x, key_origin): (i64, i64),
    samples: i64,
) -> AudioPiece {
    let audio = c.audio.as_ref().expect("has audio");
    let heard = played(m, c, audio, format);
    let (path, origin) = origin_of(m);
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    let speed = c.speed_at(x);
    let per_frame = f64::from(rate) / fps.as_f64();
    let since = fps.frame_to_sample(x, rate) - fps.frame_to_sample(c.start, rate);
    let source_sample = if c.speed.is_none() {
        fps.frame_to_sample(c.source_at(x), rate) + (c.phase * per_frame).round() as i64
    } else if speed == 0.0 {
        return AudioPiece::Silence { samples };
    } else if c.constant_speed().is_some() {
        fps.frame_to_sample(c.source_in, rate)
            + ((c.phase + c.pace().sound(0.0)) * per_frame + since as f64 * speed).round() as i64
    } else {
        let k = x - c.start;
        let at = c.phase + c.pace().sound_in(k, since as f64 / per_frame);
        fps.frame_to_sample(c.source_in, rate) + (at * per_frame).round() as i64
    };
    let keyed_at = fps.frame_to_sample(key_origin, rate) as f64 + since as f64;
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
        media: c.media.as_str().into(),
        path: Box::new(path),
        stream: audio.stream,
        heard,
        origin,
        source_sample,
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

pub fn composition_size(p: &Project, c: &Clip) -> (u32, u32) {
    let own = p.media(&c.media).and_then(|m| m.info.video.as_ref());
    own.map_or_else(
        || {
            let f = p.format();
            (f.width, f.height)
        },
        crate::model::VideoInfo::display_size,
    )
}

pub fn composition_alone(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, true)
}

pub fn node_input(p: &Project, clip: &str, node: &str) -> Result<RenderPlan> {
    let input = node_of(p, clip, node)?.input.clone().ok_or_else(|| {
        Error::invalid(format!(
            "{node} of {clip} has no input: a track follows the picture that comes in"
        ))
    })?;
    alone(p, clip, Some(&input), true)
}

pub fn node_output(p: &Project, clip: &str, node: &str) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
    let plain = crate::model::Composition::plain();
    let comp = c
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .unwrap_or(&plain);
    let n = comp
        .node(node)
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))?;
    alone(p, clip, (n.tool != Tool::MediaOut).then_some(node), true)
}

pub fn own_picture(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, true)
}

pub fn lens_source(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, false)
}

fn node_of<'a>(p: &'a Project, clip: &str, node: &str) -> Result<&'a Node> {
    p.clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .and_then(|k| k.node(node))
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))
}

fn alone(
    p: &Project,
    clip: &str,
    input: Option<&str>,
    keep_composition: bool,
) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let frames = crate::composition::Frames::of(p, &c);
    let clock = &frames.clock;
    let mut alone = p.clone();
    alone.settings = p.flat_settings();
    alone.timelines.clear();
    alone.recent.clear();
    (alone.settings.width, alone.settings.height) = composition_size(p, &c);
    let own = p.media(&c.media).and_then(|m| m.info.video.as_ref());
    if let Some(v) = own.filter(|_| clock.rates.is_some()) {
        alone.settings.fps = v.fps;
    }
    let length = frames.last - frames.first + 1;
    let owner = c
        .adjustment
        .then(|| {
            alone
                .tracks
                .iter()
                .position(|t| t.clips.iter().any(|x| x.id == c.id))
        })
        .flatten();
    for (ti, t) in alone.tracks.iter_mut().enumerate() {
        if owner.is_some_and(|at| ti < at && t.kind == TrackKind::Video) {
            continue;
        }
        t.clips.retain(|x| x.id == c.id);
        t.transitions.clear();
        t.video_enabled = true;
        for x in &mut t.clips {
            x.enabled = true;
            if !c.adjustment {
                x.start = 0;
                x.duration = length;
                x.source_in = frames.zero + frames.first;
                x.speed = None;
            }
            x.audio = None;
            x.picture = keep_composition
                .then(|| x.picture.take())
                .flatten()
                .and_then(|p| p.into_inner().composition)
                .map(|mut composition| {
                    if let Some(input) = &input {
                        composition.cut_at(input);
                    }
                    Shared::new(Picture {
                        composition: Some(composition),
                        ..Picture::default()
                    })
                });
        }
    }
    let (from, to) = match c.adjustment {
        true => (c.start, c.end()),
        false => (0, length),
    };
    let mut plan = flatten(&alone, from, to)?;
    plan.audio.clear();
    plan.strips.clear();
    plan.buses.clear();
    plan.bus = 0;
    plan.colors = timeline_colors(p);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    Ok(plan)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipExport {
    pub timeline_effects: bool,
    pub source_resolution: bool,
}

pub fn flatten_clip(p: &Project, clip: &str) -> Result<RenderPlan> {
    flatten_clip_with(p, clip, ClipExport::default())
}

pub fn flatten_clip_with(p: &Project, clip: &str, opts: ClipExport) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let parts: Vec<String> = std::iter::once(c.id.clone()).chain(p.tied(&c.id)).collect();
    let owner = p
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video && t.clips.iter().any(|x| parts.contains(&x.id)));
    let mut alone = p.clone();
    if opts.source_resolution
        && let Some(v) = p.media(&c.media).and_then(|m| m.info.video.as_ref())
    {
        alone.set_open_size(v.display_size());
    }
    for (ti, t) in alone.tracks.iter_mut().enumerate() {
        let upper_video = opts.timeline_effects
            && t.kind == TrackKind::Video
            && t.video_enabled
            && owner.is_some_and(|at| ti > at);
        t.clips.retain(|x| {
            parts.contains(&x.id)
                || (upper_video
                    && (x.adjustment || x.title.is_some() || x.generates())
                    && x.start < c.end()
                    && x.end() > c.start)
        });
        if upper_video {
            let kept: HashSet<&str> = t.clips.iter().map(|x| x.id.as_str()).collect();
            let has = |id: &Option<String>| id.as_deref().is_some_and(|id| kept.contains(id));
            t.transitions.retain(|tr| {
                (tr.from.is_none() || has(&tr.from))
                    && (tr.to.is_none() || has(&tr.to))
                    && (has(&tr.from) || has(&tr.to))
            });
        } else {
            t.transitions.clear();
        }
    }
    let (rates, fields) = own_rates(p, &c).unwrap_or_default();
    if let Some(r) = rates {
        at_own_rate(p, &mut alone, &c, r);
    }
    let (a, b) = alone
        .clip(&c.id)
        .map_or((c.start, c.end()), |x| (x.start, x.end()));
    let mut plan = flatten(&alone, a, b)?;
    if let (Some(r), Some(g)) = (rates, plan.timeline_grade.as_mut()) {
        g.map_key_frames(|f| r.frame(f));
    }
    plan.colors = timeline_colors(p);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.fields = fields;
    plan.name = c
        .name
        .clone()
        .or_else(|| p.media(&c.media).map(|m| stem(&m.name)))
        .unwrap_or_else(|| c.id.clone());
    Ok(plan)
}

fn own_rates(p: &Project, c: &Clip) -> Option<(Option<crate::ops::conform::Rates>, bool)> {
    let m = p.media(&c.media).filter(|m| !m.is_still())?;
    let fields = m.info.video.as_ref()?.fields.is_some();
    let rate = m.rate(p.settings.fps);
    let rate = match fields {
        true => Rational::new(rate.num() * 2, rate.den()).ok()?,
        false => rate,
    };
    Some((crate::ops::conform::Rates::new(p.fps(), rate), fields))
}

fn at_own_rate(p: &Project, alone: &mut Project, c: &Clip, r: crate::ops::conform::Rates) {
    let per = r.to.over(r.from);
    let x = c.source_in as f64 + c.phase;
    let lead = x - shown_frame(per, x) as f64 / per.as_f64();
    alone.set_open_fps(r.to);
    for t in &mut alone.tracks {
        for q in &mut t.clips {
            if !q.is_block() {
                let at = (q.source_in as f64 + q.phase - lead).max(0.0);
                (q.source_in, q.phase) = (at.floor() as i64, at - at.floor());
            }
        }
        crate::ops::conform::track(p, t, r);
    }
}

pub fn generator_tape(p: &Project, generator: &Generator, a: i64, b: i64) -> Result<RenderPlan> {
    let mut alone = p.clone();
    for t in &mut alone.tracks {
        t.clips.clear();
        t.transitions.clear();
        t.video_enabled = true;
    }
    let clip = crate::ops::block_clip(
        String::from("generator"),
        (0, b),
        None,
        Some(generator.clone()),
        false,
    );
    alone
        .track_mut(crate::ops::MAIN)
        .expect("every project has V1")
        .clips
        .push(clip);
    let mut plan = flatten(&alone, a, b)?;
    plan.colors = timeline_colors(p);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.timeline_grade = None;
    plan.name = crate::generators::name(generator).to_string();
    Ok(plan)
}

pub fn compound_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    crate::ops::compound::open_pooled(&mut alone, id)?;
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (crate::ops::compound::length(&alone, k), k.name.clone());
    if k.multicam {
        alone.tracks.retain(|t| t.number() == 1);
    }
    let mut plan = flatten(&alone, 0, frames)?;
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub fn timeline_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    let tid = crate::ops::timelines::open(&mut alone, id)?;
    let name = alone
        .find_timeline(&tid)
        .map_or_else(|| tid.clone(), |t| t.name.clone());
    let frames = alone.end();
    let mut plan = flatten(&alone, 0, frames)?;
    plan.name = name;
    Ok(plan)
}

pub fn sound_alone(p: &Project, clip: &str) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let parts: Vec<&Clip> = std::iter::once(c.id.clone())
        .chain(p.tied(&c.id))
        .filter_map(|id| p.clip(&id))
        .filter(|x| x.audio.is_some())
        .collect();
    if parts.is_empty() {
        return Err(Error::invalid(format!("{clip} has no sound")));
    }
    let from = parts.iter().map(|x| x.start).min().unwrap_or(0).max(0);
    let to = parts.iter().map(|x| x.end()).max().unwrap_or(0);
    let ids: Vec<String> = parts.iter().map(|x| x.id.clone()).collect();
    let mut alone = p.clone();
    for t in &mut alone.tracks {
        t.clips.retain(|x| ids.contains(&x.id));
        t.transitions.clear();
        t.muted = false;
        t.solo = false;
        t.solo_safe = false;
        t.volume_db = 0.0;
        t.voice_isolation = None;
        t.dialogue_leveler = None;
        t.duck = None;
        t.inserts.clear();
        t.effects_in = true;
        t.effects_order = Default::default();
        t.trim_db = 0.0;
        t.polarity = false;
        t.dynamics = None;
        t.equalizer = None;
        t.pan = 0.0;
        t.pan_on = true;
        t.outputs = vec![crate::model::FIRST_BUS.to_string()];
        t.sends.clear();
        t.vca = None;
        t.automation = Default::default();
        for x in &mut t.clips {
            x.enabled = true;
            if let Some(s) = x.audio.as_mut() {
                s.gain_db = 0.0;
                s.gain_keys.clear();
                s.muted = false;
                s.pan = 0.0;
                s.pan_on = true;
                s.pan_keys.clear();
                s.equalizer = None;
                s.dialogue_leveler = None;
                s.compressor = None;
                s.noise_reduction = None;
                s.reverb = None;
                s.voice_isolation = None;
            }
        }
    }
    let mut plan = flatten(&alone, from, to)?;
    plan.buses.clear();
    plan.bus = 0;
    Ok(plan)
}

pub fn clip_frame(p: &Project, clip: &str, at: i64) -> Result<VideoPiece> {
    frame_alone(p, clip, at, |_| None)
}

pub fn graded_frame(p: &Project, clip: &str, at: i64) -> Result<VideoPiece> {
    frame_alone(p, clip, at, |picture| {
        Some(Shared::new(Picture {
            grade: Some(picture?.into_inner().grade?),
            ..Picture::default()
        }))
    })
}

fn frame_alone(
    p: &Project,
    clip: &str,
    at: i64,
    kept: fn(Option<Shared<Picture>>) -> Option<Shared<Picture>>,
) -> Result<VideoPiece> {
    let mut alone = p.clone();
    for t in &mut alone.tracks {
        t.clips.retain(|x| x.id == clip);
        t.transitions.clear();
        for x in &mut t.clips {
            x.picture = kept(x.picture.take());
        }
    }
    flatten(&alone, at, at + 1)?
        .video
        .into_iter()
        .next()
        .ok_or_else(|| Error::not_found(format!("no frame {at} of {clip}")))
}

pub fn media_frame(p: &Project, m: &Media, at: i64) -> VideoPiece {
    match &m.info.video {
        Some(_) => VideoPiece::Source {
            pace: Default::default(),
            media: m.id.clone(),
            path: m.path.clone(),
            origin: m.origin(),
            source_frame: at,
            phase: 0.0,
            per_frame: per_frame(m, p.settings.fps, p.fps()),
            frames: 1,
            image: image_of(m),
            color_space: m.color_space,
            alpha_mode: m.alpha_mode,
            upscale: upscale_of(m.upscale, &p.settings),
            retime: Retime::Nearest,
            placed: Vec::new(),
            cache: Default::default(),
            excluded: false,
            made: None,
            input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
            camera_raw: raw_for(&p.settings.camera_raw, None, m),
        },
        None => VideoPiece::black(1),
    }
}

pub fn media_frame_at(p: &Project, m: &Media, at: f64) -> VideoPiece {
    let first = at.floor();
    let mut piece = media_frame(p, m, first as i64);
    if let VideoPiece::Source { phase, .. } = &mut piece {
        *phase = at - first;
    }
    piece
}

pub fn media_clip_frame(p: &Project, m: &Media, at: i64) -> VideoPiece {
    let ((first, _), shift) = p.on_timeline(m, (at, at));
    let mut piece = media_frame(p, m, first);
    if let VideoPiece::Source { phase, .. } = &mut piece {
        *phase = shift;
    }
    piece
}

/// A media item's place on a source tape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeEntry {
    pub media: String,
    /// First tape frame.
    pub start: i64,
    pub frames: i64,
}

pub fn tape(p: &Project, media: &[String]) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    laid_out(p, media, p.fps())
}

pub fn clip_tape(p: &Project, media: &str) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let m = found(p.media(media), media)?;
    laid_out(p, std::slice::from_ref(&m.id), m.rate(p.settings.fps))
}

pub fn camera_tape(
    p: &Project,
    camera: &crate::multicam::GridCamera,
    end: i64,
) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    let sample = |t: i64| fps.frame_to_sample(t, rate);
    let entries: Vec<TapeEntry> = camera
        .files
        .iter()
        .map(|f| TapeEntry {
            media: f.media.clone(),
            start: f.at,
            frames: f.frames,
        })
        .collect();
    if entries.is_empty() {
        return Err(Error::invalid("no media to show"));
    }
    let mut cuts = vec![0, end];
    cuts.extend(entries.iter().flat_map(|e| [e.start, e.start + e.frames]));
    cuts.sort_unstable();
    cuts.dedup();
    let pool = p.pool();
    let (mut video, mut lane) = (Vec::new(), Vec::new());
    for cut in cuts.windows(2) {
        let (a, b) = (cut[0], cut[1]);
        let samples = sample(b) - sample(a);
        let Some(e) = entries
            .iter()
            .find(|e| (e.start..e.start + e.frames).contains(&a))
        else {
            push_video(&mut video, VideoPiece::black(b - a));
            push_audio(&mut lane, AudioPiece::Silence { samples });
            continue;
        };
        let m = found(pool.get(e.media.as_str()).copied(), &e.media)?;
        let from = a - e.start;
        let (path, origin) = origin_of(m);
        push_video(
            &mut video,
            VideoPiece::Source {
                pace: Default::default(),
                media: e.media.clone(),
                path,
                origin,
                source_frame: from,
                phase: 0.0,
                per_frame: per_frame(m, p.settings.fps, fps),
                frames: b - a,
                image: image_of(m),
                color_space: m.color_space,
                alpha_mode: m.alpha_mode,
                upscale: upscale_of(m.upscale, &p.settings),
                retime: Retime::Nearest,
                placed: Vec::new(),
                cache: Default::default(),
                excluded: false,
                made: None,
                input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
                camera_raw: raw_for(&p.settings.camera_raw, None, m),
            },
        );
        push_audio(&mut lane, sound_of(p, m, from, fps, samples));
    }
    Ok((tape_plan(p, fps, end, video, lane), entries))
}

fn tape_plan(
    p: &Project,
    fps: Rational,
    frames: i64,
    video: Vec<VideoPiece>,
    lane: Vec<AudioPiece>,
) -> RenderPlan {
    let s = &p.settings;
    RenderPlan {
        fps,
        width: s.width,
        height: s.height,
        sample_rate: s.sample_rate,
        channels: s.channels,
        frames,
        video,
        audio: vec![lane],
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, frames),
        lead: 0,
        name: "tape".into(),
        colors: TimelineSpace::Sdr,
        output_colors: None,
        resize_filter: p.resize_filter(),
        output_lut: None,
        timeline_grade: None,
        fields: false,
    }
}

pub fn places_sound(p: &Project, rows: &[crate::model::GroupRow]) -> Result<RenderPlan> {
    let s = &p.settings;
    let sample = |t: i64| s.fps.frame_to_sample(t, s.sample_rate);
    let end = rows
        .iter()
        .flat_map(|r| &r.clips)
        .map(|c| c.at + crate::multicam::visible(p, c))
        .max()
        .unwrap_or(0);
    let mut audio = Vec::with_capacity(rows.len());
    for row in rows {
        let mut lane = Vec::new();
        let mut t = 0;
        for (i, c) in row.clips.iter().enumerate() {
            let m = found(p.media(&c.media), &c.media)?;
            push_audio(
                &mut lane,
                AudioPiece::Silence {
                    samples: sample(c.at) - sample(t),
                },
            );
            let next = row.clips.get(i + 1).map_or(i64::MAX, |n| n.at);
            t = (c.at + crate::multicam::visible(p, c)).min(next);
            let samples = sample(t) - sample(c.at);
            push_audio(&mut lane, sound_of(p, m, c.head, s.fps, samples));
        }
        push_audio(
            &mut lane,
            AudioPiece::Silence {
                samples: sample(end) - sample(t),
            },
        );
        audio.push(lane);
    }
    Ok(RenderPlan {
        fps: s.fps,
        width: s.width,
        height: s.height,
        sample_rate: s.sample_rate,
        channels: s.channels,
        frames: end,
        video: vec![VideoPiece::black(end)],
        audio,
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, end),
        lead: 0,
        name: "places".into(),
        colors: TimelineSpace::Sdr,
        output_colors: None,
        resize_filter: p.resize_filter(),
        output_lut: None,
        timeline_grade: None,
        fields: false,
    })
}

fn sound_of(p: &Project, m: &Media, head: i64, fps: Rational, samples: i64) -> AudioPiece {
    if m.info.audio.is_empty() {
        return AudioPiece::Silence { samples };
    }
    let (path, origin) = origin_of(m);
    AudioPiece::Source {
        speed: 1.0,
        joined: false,
        elastic_wave: crate::model::ElasticWave::Off,
        opens: true,
        media: m.id.as_str().into(),
        path: Box::new(path),
        stream: 0,
        heard: None,
        origin,
        source_sample: fps.frame_to_sample(head, p.settings.sample_rate),
        samples,
        gain_db: 0.0,
        silent: false,
        fade: None,
        edges: Box::default(),
        isolation: None,
        keyed: None,
        pan: 0.0,
        pan_keyed: None,
        equalizer: None,
        leveler: None,
        compressor: None,
        noise_reduction: None,
        reverb: None,
        plugins: Box::default(),
    }
}

fn laid_out(p: &Project, media: &[String], fps: Rational) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let s = &p.settings;
    let sample = |t: i64| fps.frame_to_sample(t, s.sample_rate);
    let (mut video, mut lane, mut entries) = (Vec::new(), Vec::new(), Vec::new());
    let pool = p.pool();
    let mut t = 0;
    for id in media {
        let m = found(pool.get(id.as_str()).copied(), id)?;
        let frames = p.frames_of(m, fps);
        if frames <= 0 {
            continue;
        }
        let (path, origin) = origin_of(m);
        if m.info.video.is_some() {
            push_video(
                &mut video,
                VideoPiece::Source {
                    pace: Default::default(),
                    media: id.to_string(),
                    path,
                    origin,
                    source_frame: 0,
                    phase: 0.0,
                    per_frame: per_frame(m, p.settings.fps, fps),
                    frames,
                    image: image_of(m),
                    color_space: m.color_space,
                    alpha_mode: m.alpha_mode,
                    upscale: upscale_of(m.upscale, &p.settings),
                    retime: Retime::Nearest,
                    placed: Vec::new(),
                    cache: Default::default(),
                    excluded: false,
                    made: None,
                    input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
                    camera_raw: raw_for(&p.settings.camera_raw, None, m),
                },
            );
        } else {
            push_video(&mut video, VideoPiece::black(frames));
        }
        let samples = sample(t + frames) - sample(t);
        push_audio(&mut lane, sound_of(p, m, 0, fps, samples));
        entries.push(TapeEntry {
            media: id.to_string(),
            start: t,
            frames,
        });
        t += frames;
    }
    if entries.is_empty() {
        return Err(Error::invalid("no media to show"));
    }
    Ok((tape_plan(p, fps, t, video, lane), entries))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanPiece {
    pub media: String,
    pub range: (i64, i64),
}

pub fn span_pieces(entries: &[TapeEntry], mark_in: i64, mark_out: i64) -> Vec<SpanPiece> {
    let mut out = Vec::new();
    for e in entries {
        let end = e.start + e.frames;
        let a = mark_in.max(e.start);
        let b = mark_out.min(end);
        if b > a {
            out.push(SpanPiece {
                media: e.media.clone(),
                range: (a - e.start, b - e.start),
            });
        }
    }
    out
}

pub fn active_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    match (mark_in, mark_out) {
        (None, None) => None,
        (Some(i), Some(o)) => (o > i).then_some((i, o)),
        (Some(i), None) => {
            let end = entries
                .iter()
                .find(|e| e.start <= i && i < e.start + e.frames)
                .map(|e| e.start + e.frames)?;
            (end > i).then_some((i, end))
        }
        (None, Some(o)) => {
            let frame = o - 1;
            let start = entries
                .iter()
                .find(|e| e.start <= frame && frame < e.start + e.frames)
                .map(|e| e.start)?;
            (o > start).then_some((start, o))
        }
    }
}

pub fn crossing_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    let (i, o) = (mark_in?, mark_out?);
    (span_pieces(entries, i, o).len() > 1).then_some((i, o))
}

fn stem(name: &str) -> String {
    std::path::Path::new(name)
        .file_stem()
        .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::Fixture;

    fn fixture() -> Fixture {
        Fixture::new(&[(10.0, true), (4.0, true), (8.0, false)])
    }

    #[test]
    fn sections_of_an_inner_clip_end_with_the_run_of_the_compound_clip() {
        let speed = |list: &[(i64, f64, f64)]| crate::model::Speed {
            sections: list
                .iter()
                .map(|&(at, from, speed)| Section {
                    at,
                    from,
                    speed,
                    ease: None,
                })
                .collect::<Vec<_>>()
                .into(),
            skip: 0,
            effect: None,
        };
        let mut f = fixture();
        let id = f.append("m1", 0, 70);
        let mut c = f.editor.project().clip(&id).unwrap().clone();
        c.speed = Some(speed(&[(0, 0.0, 2.0), (10, 20.0, 1.0)]));
        let own = speed(&[(0, 0.0, 1.0), (20, 20.0, 2.0), (40, 60.0, 1.0)]);
        let made = composed_over(&own, &c, 0);
        let got: Vec<_> = made
            .sections
            .iter()
            .map(|s| (s.at, s.from, s.speed))
            .collect();
        assert_eq!(got, [(0, 0.0, 2.0), (10, 20.0, 2.0), (30, 60.0, 1.0)]);
    }

    fn req(f: &mut Fixture, method: &str, params: serde_json::Value) {
        f.ok(json!({"method": method, "params": params}));
    }

    fn dissolve(
        f: &Fixture,
        from: Option<&str>,
        to: Option<&str>,
        before: i64,
        after: i64,
    ) -> Project {
        let mut p = f.editor.project().clone();
        p.track_mut("V1")
            .unwrap()
            .transitions
            .push(crate::model::Transition {
                id: "t1".into(),
                from: from.map(Into::into),
                to: to.map(Into::into),
                before,
                after,
                otio: json!({"OTIO_SCHEMA": "Transition.1", "transition_type": "SMPTE_Dissolve"})
                    .into(),
            });
        p
    }

    fn cross_fade(
        f: &Fixture,
        from: Option<&str>,
        to: Option<&str>,
        before: i64,
        after: i64,
    ) -> Project {
        let mut p = f.editor.project().clone();
        p.track_mut("A1")
            .unwrap()
            .transitions
            .push(crate::model::Transition {
                id: "t1".into(),
                from: from.map(Into::into),
                to: to.map(Into::into),
                before,
                after,
                otio: json!({
                    "OTIO_SCHEMA": "Transition.1",
                    "transition_type": "Custom_Transition",
                    "metadata": {"Resolve_OTIO": {"Effects": {"Type": 41}}}
                })
                .into(),
            });
        p
    }

    fn heard(plan: &RenderPlan) -> Vec<Vec<String>> {
        plan.audio
            .iter()
            .map(|lane| {
                lane.iter()
                    .map(|p| match p {
                        AudioPiece::Source {
                            media,
                            source_sample,
                            samples,
                            fade,
                            ..
                        } => match fade {
                            None => format!("{media}@{source_sample}+{samples}"),
                            Some(f) => format!(
                                "{media}@{source_sample}+{samples} {} {:?} at {}/{}",
                                if f.falling { "falling" } else { "rising" },
                                f.curve,
                                f.at,
                                f.of
                            ),
                        },
                        AudioPiece::Silence { samples } => format!("silence+{samples}"),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_cross_fade_plays_the_sound_after_the_cut_on_another_lane() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let p = cross_fade(&f, Some("c2"), Some("c4"), 5, 5);
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(
            heard(&plan),
            [
                vec![
                    "m1@0+86400".to_string(),
                    "m1@86400+19200 falling Plus3Db at 0/19200".into(),
                    "silence+86400".into(),
                ],
                vec![
                    "silence+86400".to_string(),
                    "m2@9600+19200 rising Plus3Db at 0/19200".into(),
                    "m2@28800+86400".into(),
                ],
            ]
        );
    }

    #[test]
    fn a_fade_in_from_silence_stays_on_its_lane() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m1", 50, 100);
        req(&mut f, "edit.delete", json!({"clips": "c1", "lift": true}));
        let p = cross_fade(&f, None, Some("c4"), 0, 10);
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(
            heard(&plan),
            [vec![
                "silence+96000".to_string(),
                "m1@96000+19200 rising Plus3Db at 0/19200".into(),
                "m1@115200+76800".into(),
            ]]
        );
    }

    #[test]
    fn a_clip_after_a_cross_fades_cut_is_heard_at_its_share_through_it() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let p = cross_fade(&f, Some("c2"), Some("c4"), 2, 2);
        let t = p.track("A1").unwrap();
        let fades = transitions::cross_fades(&p, t);
        assert_eq!(transitions::heard_at(&fades, &t.clips[1], 49), Some(0.5));
    }

    #[test]
    fn the_middle_of_the_pan_changes_no_side() {
        assert_eq!(PanLaw::Stereo.db(0.0), (0.0, 0.0));
    }

    #[test]
    fn pan_to_the_right_lowers_the_left_and_raises_the_right() {
        assert_eq!(PanLaw::Stereo.db(25.0), (-2.5, 1.9));
    }

    #[test]
    fn pan_to_the_left_mirrors_pan_to_the_right() {
        assert_eq!(PanLaw::Stereo.db(-25.0), (1.9, -2.5));
    }

    #[test]
    fn the_far_side_of_a_pan_stops_at_minus_six_db() {
        assert_eq!(PanLaw::Stereo.db(75.0), (-6.0, 4.9));
    }

    #[test]
    fn a_full_pan_is_six_db_on_each_side() {
        assert_eq!(PanLaw::Stereo.db(100.0), (-6.0, 6.0));
    }

    #[test]
    fn a_pan_moves_in_steps_of_a_tenth_of_a_db() {
        assert_eq!(PanLaw::Stereo.db(1.5), (-0.1, 0.1));
    }

    #[test]
    fn a_centered_pan_has_unity_gains() {
        assert_eq!(PanLaw::Stereo.track_gains(0.0), (1.0, 1.0));
    }

    #[test]
    fn a_mono_track_gives_minus_three_db_on_each_side_at_the_middle() {
        assert_eq!(PanLaw::Mono.db(0.0), (-3.0, -3.0));
    }

    #[test]
    fn a_mono_track_at_half_left_gives_the_measured_gains() {
        assert_eq!(PanLaw::Mono.db(-50.0), (-0.4, -11.8));
    }

    #[test]
    fn a_full_pan_on_a_mono_track_silences_the_far_side() {
        assert_eq!(PanLaw::Mono.db(100.0), (f64::NEG_INFINITY, 0.0));
    }

    #[test]
    fn a_mono_pan_between_two_measured_values_moves_the_root_of_the_gain_in_a_line() {
        assert_eq!(PanLaw::Mono.db(-99.5), (0.0, -90.6));
    }

    #[test]
    fn a_silent_side_of_a_mono_track_leaves_its_gain_to_the_clips() {
        assert_eq!(PanLaw::Mono.track_gains(100.0), (1.0, 1.0));
    }

    #[test]
    fn a_clip_on_a_mono_track_at_full_right_is_silent_on_the_left() {
        assert_eq!(PanLaw::Mono.clip_gains(0.0, 100.0), (0.0, 1.0));
    }

    fn audio_pieces(f: &Fixture) -> Vec<AudioPiece> {
        flatten(f.editor.project(), 0, 100).unwrap().audio[0].clone()
    }

    #[test]
    fn a_clips_pan_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(&mut f, "clip.set", json!({"clips": "c1", "pan": -40.0}));
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source {
                pan,
                pan_keyed: None,
                ..
            } if pan == -40.0
        ));
    }

    #[test]
    fn keyed_pan_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
        );
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 20, "value": 100.0}),
        );
        let pieces = audio_pieces(&f);
        let AudioPiece::Source {
            pan,
            pan_keyed: Some(k),
            ..
        } = &pieces[0]
        else {
            panic!("expected pan_keyed piece");
        };
        assert_eq!((*pan, k.pan_at(k.at + 10.0 * k.per_frame)), (0.0, 0.0));
        assert_eq!(k.pan_at(k.at + 20.0 * k.per_frame), 100.0);
    }

    #[test]
    fn pan_on_false_turns_off_keyed_pan() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
        );
        req(&mut f, "clip.set", json!({"clips": "c1", "pan_on": false}));
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source {
                pan: 0.0,
                pan_keyed: None,
                ..
            }
        ));
    }

    #[test]
    fn sound_alone_clears_pan_keys() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -80.0}),
        );
        let plan = sound_alone(f.editor.project(), "c1").unwrap();
        assert!(matches!(
            plan.audio[0][0],
            AudioPiece::Source {
                pan: 0.0,
                pan_keyed: None,
                ..
            }
        ));
    }

    #[test]
    fn a_heard_equalizer_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        let eq = json!({"bands": [{"band": 2, "gain": 3.0}]});
        req(&mut f, "clip.set", json!({"clips": "c1", "equalizer": eq}));
        assert!(matches!(
            &audio_pieces(&f)[0],
            AudioPiece::Source { equalizer: Some(e), .. } if e.bands[1].gain == 3.0
        ));
    }

    #[test]
    fn a_flat_equalizer_does_not_reach_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(&mut f, "clip.set", json!({"clips": "c1", "equalizer": {}}));
        assert!(matches!(
            &audio_pieces(&f)[0],
            AudioPiece::Source {
                equalizer: None,
                ..
            }
        ));
    }

    #[test]
    fn two_clips_with_other_equalizers_stay_two_pieces() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m1", 50, 100);
        let eq = json!({"bands": [{"band": 2, "gain": 3.0}]});
        req(&mut f, "clip.set", json!({"clips": "c2", "equalizer": eq}));
        assert_eq!(audio_pieces(&f).len(), 2);
    }

    #[test]
    fn a_leveler_with_a_process_on_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        let l = json!({"reduce_loud": true});
        req(
            &mut f,
            "clip.set",
            json!({"clips": "c1", "dialogue_leveler": l}),
        );
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source {
                leveler: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn a_leveler_with_no_process_on_does_not_reach_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "clip.set",
            json!({"clips": "c1", "dialogue_leveler": {}}),
        );
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source { leveler: None, .. }
        ));
    }

    #[test]
    fn a_compressor_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(&mut f, "clip.set", json!({"clips": "c1", "compressor": {}}));
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source {
                compressor: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn a_noise_reduction_reaches_its_piece() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "clip.set",
            json!({"clips": "c1", "noise_reduction": {}}),
        );
        assert!(matches!(
            audio_pieces(&f)[0],
            AudioPiece::Source {
                noise_reduction: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn two_clips_with_other_pans_stay_two_pieces() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m1", 50, 100);
        req(&mut f, "clip.set", json!({"clips": "c2", "pan": 30.0}));
        assert_eq!(audio_pieces(&f).len(), 2);
    }

    fn auto_for_hdr_slow_motion() -> Retime {
        let f = fixture();
        let p = f.editor.project();
        let mut m = p.media("m1").unwrap().clone();
        m.info.video.as_mut().unwrap().hdr = Some(crate::model::Hdr::Pq);
        retime_at(ClipRetime::Project, 0.5, &m, &p.flat_settings())
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn auto_gives_hdr_slow_motion_ai_fast() {
        assert_eq!(auto_for_hdr_slow_motion(), Retime::AiFast);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn auto_gives_hdr_slow_motion_the_ai_of_macos() {
        assert_eq!(auto_for_hdr_slow_motion(), Retime::Macos);
    }

    #[test]
    fn a_cross_fade_of_plus_3_db_is_half_way_up_a_quarter_in() {
        assert_eq!(Curve::Plus3Db.gain(0.25), 0.5);
    }

    #[test]
    fn a_cross_fade_of_minus_3_db_is_an_eighth_up_a_quarter_in() {
        assert_eq!(Curve::Minus3Db.gain(0.25), 0.125);
    }

    #[test]
    fn a_falling_fade_is_whole_at_its_first_sample() {
        let fade = Fade {
            at: 0,
            of: 100,
            falling: true,
            curve: Curve::ZeroDb,
        };
        assert_eq!(fade.gain(0), 1.0);
    }

    #[test]
    fn a_rising_fade_is_a_quarter_up_a_quarter_in() {
        let fade = Fade {
            at: 20,
            of: 100,
            falling: false,
            curve: Curve::ZeroDb,
        };
        assert_eq!(fade.gain(5), 0.25);
    }

    fn shown(plan: &RenderPlan) -> Vec<String> {
        fn one(p: &VideoPiece) -> String {
            match p {
                VideoPiece::Source {
                    media,
                    source_frame,
                    frames,
                    ..
                } => format!("{media}@{source_frame}+{frames}"),
                VideoPiece::Black { frames, .. } => format!("black+{frames}"),
                VideoPiece::Generated { frames, .. } => format!("generated+{frames}"),
                VideoPiece::Adjustment { frames, .. } => format!("adjustment+{frames}"),
                VideoPiece::Flat { frames, .. } => format!("flat+{frames}"),
                VideoPiece::Mix { under, over } => {
                    let over: Vec<String> = over
                        .iter()
                        .map(|o| match o.ramp {
                            Some(r) => {
                                let fall = if r.falling { " falling" } else { "" };
                                format!("{} at {}/{}{fall}", one(&o.piece), r.at, r.of)
                            }
                            None => one(&o.piece),
                        })
                        .collect();
                    format!("{} over {}", over.join(", "), one(under))
                }
            }
        }
        plan.video.iter().map(one).collect()
    }

    #[test]
    fn a_dissolve_shows_each_frame_at_the_level_of_its_middle() {
        let ramp = Ramp {
            at: 0,
            of: 4,
            falling: false,
            held: false,
            moved: false,
        };
        let levels: Vec<(i64, i64)> = (0..4).map(|k| ramp.fraction(k)).collect();
        assert_eq!(levels, [(1, 8), (3, 8), (5, 8), (7, 8)]);
    }

    #[test]
    fn a_falling_level_starts_where_a_rising_one_ends() {
        let ramp = Ramp {
            at: 0,
            of: 4,
            falling: true,
            held: false,
            moved: false,
        };
        assert_eq!(ramp.fraction(0), (7, 8));
    }

    #[test]
    fn a_weight_is_the_level_in_sixty_five_thousandths_rounded() {
        let ramp = Ramp {
            at: 0,
            of: 3,
            falling: false,
            held: false,
            moved: false,
        };
        assert_eq!(ramp.weight(0), 10923);
    }

    #[test]
    fn a_dip_to_red_brings_the_color_up_then_down() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let dip = json!({"type": "dip_to_color", "color": "#ff0000"});
        req(
            &mut f,
            "edit.dissolve",
            json!({"at": 50, "transition": dip}),
        );
        let plan = flatten(f.editor.project(), 0, 100).unwrap();
        let halves: Vec<([u8; 3], bool)> = plan
            .video
            .iter()
            .filter_map(|p| {
                p.layers().into_iter().find_map(|(l, ramp)| match l {
                    VideoPiece::Generated {
                        picture: Generated::SolidColor { color },
                        ..
                    } => Some((*color, ramp?.falling)),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(halves, [([255, 0, 0], false), ([255, 0, 0], true)]);
    }

    #[test]
    fn a_fade_from_black_shows_the_clip_over_black() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m1", 50, 100);
        req(&mut f, "edit.delete", json!({"clips": "c1", "lift": true}));
        let p = dissolve(&f, None, Some("c3"), 5, 5);
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(
            shown(&plan),
            ["black+45", "m1@45+10 at 0/10 over black+10", "m1@55+45"]
        );
    }

    #[test]
    fn a_fade_to_black_shows_the_clip_falling_over_black() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m1", 50, 100);
        req(&mut f, "edit.delete", json!({"clips": "c3", "lift": true}));
        let p = dissolve(&f, Some("c1"), None, 0, 10);
        let plan = flatten(&p, 0, 60).unwrap();
        assert_eq!(
            shown(&plan),
            ["m1@0+50", "m1@50+10 at 0/10 falling over black+10"]
        );
    }

    #[test]
    fn a_cross_dissolve_shows_the_clip_after_the_cut_over_the_one_before() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let p = dissolve(&f, Some("c1"), Some("c3"), 5, 5);
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(
            shown(&plan),
            [
                "m1@0+45",
                "m1@45+10 at 0/10 falling, m2@5+10 at 0/10 over black+10",
                "m2@15+45"
            ]
        );
    }

    #[test]
    fn a_plan_starting_inside_a_dissolve_starts_its_ramp_there() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let p = dissolve(&f, Some("c1"), Some("c3"), 5, 5);
        let plan = flatten(&p, 48, 52).unwrap();
        assert_eq!(
            shown(&plan),
            ["m1@48+4 at 3/10 falling, m2@8+4 at 3/10 over black+4"]
        );
    }

    #[test]
    fn a_dissolve_whose_frames_hold_another_clip_plays_as_a_cut() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 13);
        f.append("m1", 60, 100);
        let p = dissolve(&f, Some("c1"), Some("c2"), 5, 5);
        let plan = flatten(&p, 0, 93).unwrap();
        assert_eq!(shown(&plan), ["m1@0+50", "m2@10+3", "m1@60+40"]);
    }

    #[test]
    fn a_wipe_plays_as_a_cut() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        let mut p = dissolve(&f, Some("c1"), Some("c2"), 5, 5);
        p.track_mut("V1").unwrap().transitions[0].otio =
            json!({"OTIO_SCHEMA": "Transition.1", "transition_type": "SMPTE_Wipe"}).into();
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(shown(&plan), ["m1@0+50", "m2@10+50"]);
    }

    #[test]
    fn video_pieces_follow_clips_gaps_and_disabled_clips() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        f.append("m3", 0, 50);
        f.append("m1", 100, 150);
        req(&mut f, "edit.delete", json!({"clips": "c3", "lift": true}));
        req(&mut f, "clip.set", json!({"clips": "c4", "enabled": false}));
        let plan = flatten(f.editor.project(), 0, 200).unwrap();
        let kinds: Vec<(String, i64)> = plan
            .video
            .iter()
            .map(|v| match v {
                VideoPiece::Source {
                    media,
                    source_frame,
                    frames,
                    ..
                } => (format!("{media}@{source_frame}"), *frames),
                VideoPiece::Black { frames, .. } => ("black".into(), *frames),
                VideoPiece::Generated { frames, .. } => ("generated".into(), *frames),
                VideoPiece::Adjustment { frames, .. } => ("adjustment".into(), *frames),
                VideoPiece::Flat { frames, .. } => ("flat".into(), *frames),
                VideoPiece::Mix { .. } => ("mix".into(), v.frames()),
            })
            .collect();
        assert_eq!(kinds, vec![("m1@0".into(), 100), ("black".into(), 100)]);
        assert_eq!(plan.frames, 200);
    }

    #[test]
    fn contiguous_source_pieces_merge() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(&mut f, "edit.split", json!({"at": [30, 60]}));
        let plan = flatten(f.editor.project(), 0, 100).unwrap();
        assert_eq!(plan.video.len(), 1, "a split clip renders as one read");
        assert_eq!(plan.audio[0].len(), 1);
    }

    #[test]
    fn paces_show_where_each_frame_begins() {
        let offsets = |speed, skip| {
            (0..6)
                .map(|k| Pace::of(speed, skip).offset(k))
                .collect::<Vec<_>>()
        };
        assert_eq!(offsets(0.5, 0), [0, 0, 1, 1, 2, 2]);
        assert_eq!(offsets(0.5, 1), [0, 1, 1, 2, 2, 3]);
        assert_eq!(offsets(-0.5, 0), [0, 0, -1, -1, -2, -2]);
        assert_eq!(offsets(-0.5, 1), [0, -1, -1, -2, -2, -3]);
        assert_eq!(offsets(-2.0, 0), [0, -2, -4, -6, -8, -10]);
        assert_eq!(offsets(1.0 / 3.0, 0), [0, 0, 0, 1, 1, 1]);
        assert_eq!(offsets(0.0, 4), [0; 6]);
    }

    #[test]
    fn per_clip_plans_leave_out_neighbors() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        f.append("m2", 10, 60);
        req(
            &mut f,
            "edit.audio_roll",
            json!({"clip": "c1", "edge": "tail", "by": 5}),
        );
        let plan = flatten_clip(f.editor.project(), "c3").unwrap();
        assert_eq!(plan.range, (100, 150));
        assert!(matches!(
            plan.video[0],
            VideoPiece::Source {
                source_frame: 10,
                phase: 0.0,
                per_frame: Rational::ONE,
                frames: 50,
                ..
            }
        ));
        assert!(matches!(
            plan.audio[0][1],
            AudioPiece::Source {
                source_sample: 28_800,
                samples: 86_400,
                ..
            }
        ));
        assert_eq!(plan.name, "2");
    }

    #[test]
    fn edge_dissolve_on_compound_clip_applies_ramps_to_both_sides() {
        let mut f = fixture();
        let a = f.append("m1", 0, 60);
        req(&mut f, "edit.compound", json!({"clips": [a]}));
        let comp = f.editor.project().tracks[0].clips[0].id.clone();
        req(
            &mut f,
            "edit.trim",
            json!({"clip": comp, "edge": "tail", "to": "50f", "ripple": true}),
        );
        f.append("m2", 10, 60);
        let right = f.editor.project().tracks[0].clips[1].id.clone();
        let p = dissolve(&f, Some(&comp), Some(&right), 5, 5);
        let plan = flatten(&p, 0, 100).unwrap();
        assert_eq!(plan.video.len(), 3);
        let VideoPiece::Mix { under, over } = &plan.video[1] else {
            panic!("expected mix across edge dissolve");
        };
        let mut pieces: Vec<&VideoPiece> = vec![under.as_ref()];
        pieces.extend(over.iter().map(|o| &o.piece));
        assert!(pieces.iter().any(|p| {
            matches!(p, VideoPiece::Source { media, .. } if media == "m1")
                && p.placed()
                    .iter()
                    .any(|x| x.ramp.is_some_and(|r| r.falling && (r.at, r.of) == (0, 10)))
        }));
        assert!(over.iter().any(|o| {
            matches!(&o.piece, VideoPiece::Source { media, .. } if media == "m2")
                && o.ramp
                    .is_some_and(|r| !r.falling && (r.at, r.of) == (0, 10))
        }));
    }

    #[test]
    fn smooth_cut_on_compound_clip_keeps_smooth_transition() {
        let mut f = fixture();
        let a = f.append("m1", 0, 60);
        req(&mut f, "edit.compound", json!({"clips": [a]}));
        let comp = f.editor.project().tracks[0].clips[0].id.clone();
        req(
            &mut f,
            "edit.trim",
            json!({"clip": comp, "edge": "tail", "to": "50f", "ripple": true}),
        );
        f.append("m2", 10, 60);
        req(
            &mut f,
            "edit.dissolve",
            json!({
                "track": "V1",
                "at": 50,
                "before": 5,
                "after": 5,
                "transition": {"type": "smooth_cut"},
            }),
        );
        let plan = flatten(f.editor.project(), 45, 55).unwrap();
        assert!(plan.video.iter().any(|v| {
            matches!(v, VideoPiece::Mix { over, .. } if over.iter().any(|o| o.smooth.is_some()))
        }));
    }

    #[test]
    fn flatten_layers_adjustment_over_video_and_gap() {
        let mut f = fixture();
        f.append("m1", 0, 50);
        req(
            &mut f,
            "adjustment.add",
            json!({"at": "25f", "duration": "50f", "track": "V2"}),
        );
        req(
            &mut f,
            "adjustment.add",
            json!({"at": "25f", "duration": "25f", "track": "V3"}),
        );
        let plan = flatten(f.editor.project(), 0, 75).unwrap();
        assert_eq!(
            shown(&plan),
            vec![
                "m1@0+25",
                "adjustment+25, adjustment+25 over m1@25+25",
                "adjustment+25 over black+25",
            ]
        );
    }

    #[test]
    fn composition_alone_keeps_below_for_adjustment() {
        let mut f = fixture();
        f.append("m1", 0, 100);
        req(
            &mut f,
            "adjustment.add",
            json!({"at": "20f", "duration": "30f", "track": "V2"}),
        );
        let id = f.editor.project().track("V2").unwrap().clips[0].id.clone();
        let alone = composition_alone(f.editor.project(), &id).unwrap();
        assert_eq!(alone.range, (20, 50));
        assert_eq!(shown(&alone), vec!["adjustment+30 over m1@20+30"]);
    }

    #[test]
    fn gain_keys_at_elastic_wave_off_use_clip_content_origin() {
        let mut f = fixture();
        let v = f.append("m1", 0, 120);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "speed", "at": "60f"}),
        );
        req(
            &mut f,
            "speed.move",
            json!({"clips": [v], "at": "60f", "to": "80f"}),
        );
        let a = f.editor.project().track("A1").unwrap().clips[0].id.clone();
        req(&mut f, "edit.split", json!({"clips": [v, a], "at": "80f"}));
        let r_id = f.editor.project().track("A1").unwrap().clips[1].id.clone();
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [r_id], "param": "volume", "at": "80f", "value": 0.0}),
        );
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [r_id], "param": "volume", "at": "100f", "value": -20.0}),
        );
        req(
            &mut f,
            "clip.set",
            json!({"clips": [r_id], "elastic_wave": "off"}),
        );
        let built = flatten(f.editor.project(), 80, 120).unwrap();
        let keyed = built.audio[0]
            .iter()
            .filter_map(|p| match p {
                AudioPiece::Source { keyed: Some(k), .. } => Some(k),
                _ => None,
            })
            .next()
            .unwrap();
        assert_eq!((keyed.at / keyed.per_frame).round() as i64, 80);
        assert!((keyed.gain(keyed.at) - 1.0).abs() < 1e-4);
        assert!((keyed.gain(keyed.at + 20.0 * keyed.per_frame) - 0.1).abs() < 1e-4);
    }

    #[test]
    fn sdr_timeline_colors_omit_colors_in_json() {
        let mut f = fixture();
        f.append("m1", 0, 30);
        let sdr = flatten(f.editor.project(), 0, 30).unwrap();
        assert_eq!(sdr.colors, TimelineSpace::Sdr);
        assert!(serde_json::to_value(&sdr).unwrap().get("colors").is_none());
    }

    #[test]
    fn davinci_wide_gamut_project_timeline_colors_resolve_and_serialize() {
        let mut f = fixture();
        f.append("m1", 0, 30);
        req(
            &mut f,
            "project.set",
            json!({"timeline_colors": "davinci_wide_gamut"}),
        );
        let dwg = flatten(f.editor.project(), 0, 30).unwrap();
        assert_eq!(dwg.colors, TimelineSpace::DaVinciWideGamut);
        assert_eq!(
            serde_json::to_value(&dwg).unwrap()["colors"],
            json!("davinci_wide_gamut")
        );
    }

    #[test]
    fn timeline_own_davinci_wide_gamut_overrides_project_sdr() {
        let mut f = fixture();
        f.append("m1", 0, 30);
        let tid = f.editor.project().timelines[0].id.clone();
        req(
            &mut f,
            "timeline.set",
            json!({"timeline": tid, "own": {"timeline_colors": "davinci_wide_gamut"}}),
        );
        let own = flatten(f.editor.project(), 0, 30).unwrap();
        assert_eq!(own.colors, TimelineSpace::DaVinciWideGamut);
    }

    #[test]
    fn p3_and_rec2020_timeline_and_output_colors_round_trip() {
        let mut f = fixture();
        f.append("m1", 0, 30);
        for (wire, space) in [
            ("p3_d65", TimelineSpace::P3D65),
            ("p3_d65_gamma24", TimelineSpace::P3D65Gamma24),
            ("p3_dci", TimelineSpace::P3Dci),
            ("p3_d60", TimelineSpace::P3D60),
            ("rec2020", TimelineSpace::Rec2020),
        ] {
            req(&mut f, "project.set", json!({"timeline_colors": wire}));
            let plan = flatten(f.editor.project(), 0, 30).unwrap();
            assert_eq!(plan.colors, space);
            assert_eq!(plan.output_colors, None);
            assert_eq!(plan.output_space(None), space);
            assert_eq!(serde_json::to_value(&plan).unwrap()["colors"], json!(wire));
        }
        req(
            &mut f,
            "project.set",
            json!({"timeline_colors": "rec2020", "output_colors": "sdr"}),
        );
        let plan = flatten(f.editor.project(), 0, 30).unwrap();
        assert_eq!(plan.colors, TimelineSpace::Rec2020);
        assert_eq!(plan.output_colors, Some(TimelineSpace::Sdr));
        assert_eq!(plan.output_space(None), TimelineSpace::Sdr);
        assert_eq!(plan.output_space(Some(Hdr::Pq)), TimelineSpace::Pq);
        let tid = f.editor.project().timelines[0].id.clone();
        req(
            &mut f,
            "timeline.set",
            json!({"timeline": tid, "own": {"timeline_colors": "sdr", "output_colors": "p3_dci"}}),
        );
        let own = flatten(f.editor.project(), 0, 30).unwrap();
        assert_eq!(own.colors, TimelineSpace::Sdr);
        assert_eq!(own.output_colors, Some(TimelineSpace::P3Dci));
        assert_eq!(own.output_space(None), TimelineSpace::P3Dci);
    }

    #[test]
    fn auto_colors_returns_sdr_when_no_media_is_hdr() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        f.append("m1", 0, 20);
        f.append("m2", 0, 40);
        assert_eq!(auto_colors(f.editor.project()), TimelineSpace::Sdr);
    }

    #[test]
    fn auto_colors_returns_pq_for_majority_pq_media() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        f.append("m1", 0, 20);
        f.append("m2", 0, 40);
        let mut p = f.editor.project().clone();
        p.media[1].info.video.as_mut().unwrap().hdr = Some(crate::model::Hdr::Pq);
        assert_eq!(auto_colors(&p), TimelineSpace::Pq);
    }

    #[test]
    fn auto_colors_uses_bt709_override_over_pq_stream() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        f.append("m1", 0, 20);
        f.append("m2", 0, 40);
        let mut p = f.editor.project().clone();
        p.media[1].info.video.as_mut().unwrap().hdr = Some(crate::model::Hdr::Pq);
        p.media[1].color_space = ColorSpace::Bt709;
        assert_eq!(auto_colors(&p), TimelineSpace::Sdr);
    }

    #[test]
    fn auto_colors_uses_hlg_override_over_pq_stream() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        f.append("m1", 0, 20);
        f.append("m2", 0, 40);
        let mut p = f.editor.project().clone();
        p.media[1].info.video.as_mut().unwrap().hdr = Some(crate::model::Hdr::Pq);
        p.media[1].color_space = ColorSpace::Hlg;
        assert_eq!(auto_colors(&p), TimelineSpace::Hlg);
    }

    #[test]
    fn flatten_video_in_colors_matches_flatten_video_and_skips_audio() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 50);
        let p = f.editor.project();
        let full = flatten(p, 10, 11).unwrap();
        let fast = flatten_video_in_colors(p, 10, 11, TimelineSpace::Pq).unwrap();
        assert_eq!(fast.video, full.video);
        assert_eq!(fast.colors, TimelineSpace::Pq);
        assert!(fast.audio.is_empty());
        assert!(fast.strips.is_empty());
    }

    #[test]
    fn patch_video_matches_full_flatten_across_picture_edit_and_transition() {
        let mut f = Fixture::new(&[(10.0, false), (10.0, false)]);
        let _c1 = f.append("m1", 10, 50);
        let c2 = f.append("m2", 10, 50);
        let _c3 = f.append("m1", 10, 50);
        req(
            &mut f,
            "edit.dissolve",
            json!({"track": "V1", "at": 40, "before": 5, "after": 5}),
        );
        let base = flatten(f.editor.project(), 0, 120).unwrap();
        req(
            &mut f,
            "picture.set",
            json!({"clips": [c2], "zoom": [1.5, 1.5]}),
        );
        let full = flatten(f.editor.project(), 0, 120).unwrap();
        let rep = video_span(f.editor.project(), 30, 85).unwrap();
        let patched = patch_video(&base.video, (30, 85), rep);
        assert_eq!(patched, full.video);
    }

    #[test]
    fn timeline_tape_flattens_inactive_timeline_without_changing_open_timeline() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 40);
        let t1 = f.editor.project().open_id().unwrap().to_string();
        req(&mut f, "timeline.new", json!({ "name": "Selects" }));
        f.append("m1", 0, 25);
        let t2 = f.editor.project().open_id().unwrap().to_string();
        req(&mut f, "timeline.open", json!({ "timeline": t1 }));

        let plan = timeline_tape(f.editor.project(), &t2).unwrap();
        assert_eq!(plan.name, "Selects");
        assert_eq!(plan.frames, 25);
        assert_eq!(f.editor.project().open_id(), Some(t1.as_str()));
    }

    #[test]
    fn flatten_clip_with_source_resolution_uses_media_size_and_keeps_edit_sizing() {
        let mut f = Fixture::new(&[(10.0, false)]);
        let c = f.append("m1", 0, 24);
        req(
            &mut f,
            "picture.set",
            json!({"clips": [c], "zoom": [0.5, 0.5]}),
        );
        let mut p = f.editor.project().clone();
        let v = p.media[0].info.video.as_mut().unwrap();
        v.width = 320;
        v.height = 180;
        let timeline_plan = flatten_clip_with(
            &p,
            &c,
            ClipExport {
                timeline_effects: false,
                source_resolution: false,
            },
        )
        .unwrap();
        assert_eq!((timeline_plan.width, timeline_plan.height), (1920, 1080));
        let source_plan = flatten_clip_with(
            &p,
            &c,
            ClipExport {
                timeline_effects: false,
                source_resolution: true,
            },
        )
        .unwrap();
        assert_eq!((source_plan.width, source_plan.height), (320, 180));
        match &source_plan.video[0] {
            VideoPiece::Mix { over, .. } => match &over[0].piece {
                VideoPiece::Source { placed, .. } => {
                    assert_eq!(placed[0].picture.zoom, Some([0.5, 0.5]));
                }
                other => panic!("unexpected over piece {other:?}"),
            },
            other => panic!("unexpected piece {other:?}"),
        }
    }

    #[test]
    fn flatten_clip_with_timeline_effects_toggles_upper_overlays_and_keeps_timeline_grade() {
        let mut f = Fixture::new(&[(10.0, false)]);
        let c = f.append("m1", 0, 48);
        req(&mut f, "track.add", json!({"kind": "video"}));
        req(
            &mut f,
            "adjustment.add",
            json!({"track": "V2", "at": "12f", "duration": "24f"}),
        );
        let adj = f.editor.project().track("V2").unwrap().clips[0].id.clone();
        req(
            &mut f,
            "grade.set",
            json!({"clips": [adj], "gain": [1.2, 1.0, 1.0, 1.0]}),
        );
        let mut p = f.editor.project().clone();
        let mut tl_grade = Grade::usual([1920.0, 1080.0]);
        if let crate::model::GradeTool::Corrector(c) = &mut tl_grade.nodes[0].tool {
            c.gain = [1.0, 1.1, 1.0, 1.0];
        }
        p.timelines[0].grade = Some(tl_grade);
        let off = flatten_clip_with(
            &p,
            &c,
            ClipExport {
                timeline_effects: false,
                source_resolution: false,
            },
        )
        .unwrap();
        assert_eq!(shown(&off), vec!["m1@0+48"]);
        assert!(off.timeline_grade.is_some());
        let on = flatten_clip_with(
            &p,
            &c,
            ClipExport {
                timeline_effects: true,
                source_resolution: false,
            },
        )
        .unwrap();
        assert_eq!(
            shown(&on),
            vec!["m1@0+12", "adjustment+24 over m1@12+24", "m1@36+12"]
        );
        assert!(on.timeline_grade.is_some());
    }

    #[test]
    fn flatten_clip_with_timeline_effects_keeps_upper_transitions_from_linked_audio() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let _v = f.append("m1", 0, 48);
        let a = f.editor.project().track("A1").unwrap().clips[0].id.clone();
        req(&mut f, "track.add", json!({"kind": "video"}));
        req(
            &mut f,
            "adjustment.add",
            json!({"track": "V2", "at": "12f", "duration": "24f"}),
        );
        req(
            &mut f,
            "edit.dissolve",
            json!({"track": "V2", "at": 12, "before": 0, "after": 6}),
        );
        let plan = flatten_clip_with(
            f.editor.project(),
            &a,
            ClipExport {
                timeline_effects: true,
                source_resolution: false,
            },
        )
        .unwrap();
        assert_eq!(
            shown(&plan),
            vec![
                "m1@0+12",
                "adjustment+6 at 0/6 over m1@12+6",
                "adjustment+18 over m1@18+18",
                "m1@36+12",
            ]
        );
    }
}
