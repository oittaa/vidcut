use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrackFormat {
    Mono,
    #[default]
    Stereo,
    Lrc,
    Lcr,
    Lrcs,
    Lcrs,
    Quad,
    Five,
    FiveFilm,
    FiveOne,
    FiveOneFilm,
    Seven,
    SevenFilm,
    SevenOne,
    SevenOneFilm,
    Adaptive(u8),
}

pub const ADAPTIVE_MOST: u8 = 36;

impl TrackFormat {
    pub const NAMED: [TrackFormat; 15] = [
        Self::Mono,
        Self::Stereo,
        Self::Lrc,
        Self::Lcr,
        Self::Lrcs,
        Self::Lcrs,
        Self::Quad,
        Self::Five,
        Self::FiveFilm,
        Self::FiveOne,
        Self::FiveOneFilm,
        Self::Seven,
        Self::SevenFilm,
        Self::SevenOne,
        Self::SevenOneFilm,
    ];

    pub(crate) fn all() -> impl Iterator<Item = TrackFormat> {
        Self::NAMED
            .into_iter()
            .chain((1..=ADAPTIVE_MOST).map(Self::Adaptive))
    }

    pub fn channels(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Lrc | Self::Lcr => 3,
            Self::Lrcs | Self::Lcrs | Self::Quad => 4,
            Self::Five | Self::FiveFilm => 5,
            Self::FiveOne | Self::FiveOneFilm => 6,
            Self::Seven | Self::SevenFilm => 7,
            Self::SevenOne | Self::SevenOneFilm => 8,
            Self::Adaptive(n) => usize::from(n),
        }
    }

    pub(crate) fn name(self) -> String {
        match self {
            Self::Mono => "mono".into(),
            Self::Stereo => "stereo".into(),
            Self::Lrc => "lrc".into(),
            Self::Lcr => "lcr".into(),
            Self::Lrcs => "lrcs".into(),
            Self::Lcrs => "lcrs".into(),
            Self::Quad => "quad".into(),
            Self::Five => "5.0".into(),
            Self::FiveFilm => "5.0_film".into(),
            Self::FiveOne => "5.1".into(),
            Self::FiveOneFilm => "5.1_film".into(),
            Self::Seven => "7.0".into(),
            Self::SevenFilm => "7.0_film".into(),
            Self::SevenOne => "7.1".into(),
            Self::SevenOneFilm => "7.1_film".into(),
            Self::Adaptive(n) => format!("adaptive_{n}"),
        }
    }

    pub fn title(self) -> String {
        match self {
            Self::Mono => "Mono".into(),
            Self::Stereo => "Stereo".into(),
            Self::Lrc => "LRC".into(),
            Self::Lcr => "LCR".into(),
            Self::Lrcs => "LRCS".into(),
            Self::Lcrs => "LCRS".into(),
            Self::Quad => "Quad".into(),
            Self::Five => "5.0".into(),
            Self::FiveFilm => "5.0 Film".into(),
            Self::FiveOne => "5.1".into(),
            Self::FiveOneFilm => "5.1 Film".into(),
            Self::Seven => "7.0".into(),
            Self::SevenFilm => "7.0 Film".into(),
            Self::SevenOne => "7.1".into(),
            Self::SevenOneFilm => "7.1 Film".into(),
            Self::Adaptive(n) => format!("Adaptive {n}"),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Mono => "1.0".into(),
            Self::Stereo => "2.0".into(),
            Self::FiveFilm => "5.0F".into(),
            Self::FiveOneFilm => "5.1F".into(),
            Self::SevenFilm => "7.0F".into(),
            Self::SevenOneFilm => "7.1F".into(),
            Self::Adaptive(n) => format!("({n})"),
            _ => self.title(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase().replace(' ', "_");
        if let Some(n) = s.strip_prefix("adaptive_") {
            return n
                .parse()
                .ok()
                .filter(|n| (1..=ADAPTIVE_MOST).contains(n))
                .map(Self::Adaptive);
        }
        Self::NAMED.into_iter().find(|f| f.name() == s)
    }

    pub fn of_stream(channels: u16) -> Self {
        match channels {
            0 | 1 => Self::Mono,
            2 => Self::Stereo,
            n => Self::Adaptive(n.min(u16::from(ADAPTIVE_MOST)) as u8),
        }
    }

    pub fn is_stereo(&self) -> bool {
        *self == Self::Stereo
    }

    pub fn spreads_mono(self) -> bool {
        matches!(self, Self::Mono | Self::Stereo)
    }
}

/// A bus of a timeline: it mixes the tracks and the buses that output to
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "S: Deserialize<'de>"))]
#[schemars(rename = "Bus")]
pub struct Bus<S = BusOrTrack> {
    /// Its number, from 1. The id of bus 3 is `B3`. A bus keeps its number
    /// when another bus is removed.
    pub number: usize,
    /// The name in the Mixer and in the menus of the outputs.
    pub name: String,
    /// Its channels, as the type of an audio track.
    pub format: TrackFormat,
    /// The fader, in dB, from -100 to 10. -100 stands for the fader's
    /// bottom, minus infinity: the bus is silent. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// The bus is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// The buses that it outputs to (`B2`), never itself. A bus may not
    /// reach itself through other buses. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    /// The Bus Sends of this bus: its sound to more buses, each at a level
    /// and a pan of its own. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<BusSend>,
    /// The pan of what it gives to its outputs and sends, from -100 (all
    /// the way left) to 100 (all the way right), by the pan law of a track
    /// of its format. It acts on the outputs and sends to a bus of two
    /// channels or more. Its own sound and a Mono bus destination do not
    /// change. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The VCA that it is on (`VCA1`). Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
    /// The effects on the inserts of this bus, in the order that they run:
    /// at most 6. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<Insert>,
    /// Effects In: the inserts of this bus are heard. Off, each one keeps
    /// its settings, and the sound passes as it is. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub effects_in: bool,
    /// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on this bus.
    /// Left out at the default `fx_dy_eq`.
    #[serde(default, skip_serializing_if = "EffectsOrder::is_default")]
    pub effects_order: EffectsOrder,
    /// The Dynamics of this bus: a compressor with optional sidechain, a
    /// limiter, and make up gain. Expander/Gate is inactive on buses. Left
    /// out when the bus has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<TrackDynamics<S>>,
    /// The color of the bus: one of the track colors, such as `teal`. Left
    /// out for the usual bus color (`orange`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

pub const OUTPUTS_MOST: usize = 10;
pub const BUSES_MOST: usize = 256;
pub const BUS_CHANNELS_MOST: usize = 2048;

impl Bus {
    pub fn first() -> Self {
        Self::new(1, TrackFormat::Stereo)
    }

    pub fn new(number: usize, format: TrackFormat) -> Self {
        Self {
            number,
            name: format!("Bus {number}"),
            format,
            volume_db: 0.0,
            muted: false,
            outputs: Vec::new(),
            sends: Vec::new(),
            pan: 0.0,
            vca: None,
            inserts: Vec::new(),
            effects_in: true,
            effects_order: EffectsOrder::FxDyEq,
            dynamics: None,
            color: None,
        }
    }

    fn id_of(number: usize) -> String {
        format!("B{number}")
    }

    pub fn number_of(id: &str) -> Option<usize> {
        let n: usize = id.strip_prefix('B')?.parse().ok()?;
        (n >= 1 && id == Self::id_of(n)).then_some(n)
    }

    pub fn position(buses: &[Bus], id: &str) -> Option<usize> {
        let n = Self::number_of(id)?;
        buses.iter().position(|b| b.number == n)
    }
}

impl<S> Bus<S> {
    pub fn id(&self) -> String {
        Bus::id_of(self.number)
    }

    pub fn with_dynamics<T>(self, dynamics: Option<TrackDynamics<T>>) -> Bus<T> {
        Bus {
            number: self.number,
            name: self.name,
            format: self.format,
            volume_db: self.volume_db,
            muted: self.muted,
            outputs: self.outputs,
            sends: self.sends,
            pan: self.pan,
            vca: self.vca,
            inserts: self.inserts,
            effects_in: self.effects_in,
            effects_order: self.effects_order,
            dynamics,
            color: self.color,
        }
    }
}

pub const FIRST_BUS: &str = "B1";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BusOrTrack {
    Bus(String),
    Track(TrackId),
}

impl BusOrTrack {
    pub fn bus(&self) -> Option<&str> {
        match self {
            Self::Bus(id) => Some(id),
            Self::Track(_) => None,
        }
    }

    pub fn track(&self) -> Option<TrackId> {
        match self {
            Self::Track(id) => Some(*id),
            Self::Bus(_) => None,
        }
    }
}

impl std::fmt::Display for BusOrTrack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bus(id) => f.write_str(id),
            Self::Track(id) => id.fmt(f),
        }
    }
}

impl std::str::FromStr for BusOrTrack {
    type Err = vidcut_base::error::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if Bus::number_of(text).is_some() {
            return Ok(Self::Bus(text.to_string()));
        }
        text.parse()
            .map(Self::Track)
            .map_err(|_| vidcut_base::error::Error::not_found(format!("no track or bus {text}")))
    }
}

impl Serialize for BusOrTrack {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BusOrTrack {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse()
            .map_err(|e: vidcut_base::error::Error| serde::de::Error::custom(e.message))
    }
}

impl JsonSchema for BusOrTrack {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "BusOrTrack".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "pattern": "^(B|tr)[0-9]+$" })
    }
}

/// A VCA of a timeline: one fader, mute and solo for its members, the
/// audio tracks, buses and VCAs that are on it. A member keeps a fader of
/// its own, and the fader of its VCA adds to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vca {
    /// Its number, from 1 to 128. The id of VCA 3 is `VCA3`, and its name
    /// is VCA 3.
    pub number: usize,
    /// The fader, in dB, from -100 to 10. It adds to the fader of each
    /// member, and -100 adds as -100. A member is silent where the sum is
    /// -100 or less. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_db: f64,
    /// Its members are muted. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Its members are soloed. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// The VCA that it is on (`VCA2`), never itself. A VCA may not reach
    /// itself through other VCAs. Left out when it is on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<String>,
    /// The automation of this VCA: its fader and its mute over time.
    /// Left out when it has none.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::Automation::is_empty"
    )]
    pub automation: crate::automation::Automation,
    /// The automation arm button of this VCA. With Touch off, a control of
    /// an armed VCA writes in a pass of automation recording. Left out when
    /// off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation_armed: bool,
}

pub const VCAS_MOST: usize = 128;

impl Vca {
    pub fn new(number: usize) -> Self {
        Self {
            number,
            automation: crate::automation::Automation::default(),
            ..Self::default()
        }
    }

    pub fn id(&self) -> String {
        Self::id_of(self.number)
    }

    pub fn id_of(number: usize) -> String {
        format!("VCA{number}")
    }

    pub fn name(&self) -> String {
        format!("VCA {}", self.number)
    }

    pub fn number_of(id: &str) -> Option<usize> {
        let n: usize = id.strip_prefix("VCA")?.parse().ok()?;
        ((1..=VCAS_MOST).contains(&n) && id == Self::id_of(n)).then_some(n)
    }

    pub fn position(vcas: &[Vca], id: &str) -> Option<usize> {
        let n = Self::number_of(id)?;
        vcas.iter().position(|v| v.number == n)
    }

    pub fn under(vcas: &[Vca], on: Option<&str>, id: &str) -> bool {
        let mut next = on;
        for _ in 0..VCAS_MOST {
            match next {
                Some(n) if n == id => return true,
                Some(n) => next = Self::position(vcas, n).and_then(|i| vcas[i].vca.as_deref()),
                None => return false,
            }
        }
        false
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VcaLevel {
    pub volume_db: f64,
    pub muted: bool,
    pub solo: bool,
}

impl VcaLevel {
    pub fn of(vcas: &[Vca], on: Option<&str>) -> Self {
        let mut level = Self::default();
        let mut next = on;
        for _ in 0..VCAS_MOST {
            let Some(v) = next
                .and_then(|id| Vca::position(vcas, id))
                .map(|i| &vcas[i])
            else {
                break;
            };
            level.volume_db += v.volume_db;
            level.muted |= v.muted;
            level.solo |= v.solo;
            next = v.vca.as_deref();
        }
        level
    }

    pub(crate) fn of_at(vcas: &[Vca], on: Option<&str>, automation_on: bool, frame: f64) -> Self {
        let mut level = Self::default();
        let mut next = on;
        for _ in 0..VCAS_MOST {
            let Some(v) = next
                .and_then(|id| Vca::position(vcas, id))
                .map(|i| &vcas[i])
            else {
                break;
            };
            let db = if automation_on {
                v.automation
                    .at(crate::automation::Param::Fader, frame)
                    .unwrap_or(v.volume_db)
            } else {
                v.volume_db
            };
            let muted = if automation_on {
                v.automation
                    .at(crate::automation::Param::Mute, frame)
                    .map_or(v.muted, |m| m == 1.0)
            } else {
                v.muted
            };
            level.volume_db += db;
            level.muted |= muted;
            level.solo |= v.solo;
            next = v.vca.as_deref();
        }
        level
    }

    pub(crate) fn static_of(
        vcas: &[Vca],
        on: Option<&str>,
        automation_on: bool,
    ) -> (Self, bool, bool) {
        let mut level = Self::default();
        let mut has_fader = false;
        let mut has_mute = false;
        let mut next = on;
        for _ in 0..VCAS_MOST {
            let Some(v) = next
                .and_then(|id| Vca::position(vcas, id))
                .map(|i| &vcas[i])
            else {
                break;
            };
            if automation_on && !v.automation.fader.is_empty() {
                has_fader = true;
            } else {
                level.volume_db += v.volume_db;
            }
            if automation_on && !v.automation.mute.is_empty() {
                has_mute = true;
            } else {
                level.muted |= v.muted;
            }
            level.solo |= v.solo;
            next = v.vca.as_deref();
        }
        (level, has_fader, has_mute)
    }
}

/// A Bus Send of an audio track or bus: its sound to one or more buses, at
/// one level and one pan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BusSend {
    /// The buses that it goes to (`B2`), in order, at least one. None is a
    /// bus that the strip outputs to.
    pub buses: Vec<String>,
    /// The level, in dB, from -100 to 10. -100 is -inf: the send is silent.
    pub level_db: f64,
    /// The pan of the send, from -100 (all the way left) to 100 (all the
    /// way right). Only a send of a Mono track or Mono bus has a pan, and
    /// the pans of the strip and its clips do not act on it. A send of
    /// another strip takes the pan of the strip. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// Pre: the send takes the sound before the fader and the mute of its
    /// strip. On a track, a solo of another track does not silence it. Left
    /// out when off: the send takes the sound after the fader and the mute.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre: bool,
    /// Mute: the send is silent. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
}

pub const SENDS_MOST: usize = 10;

impl BusSend {
    pub fn new(bus: &str) -> Self {
        Self::shared(vec![bus.to_string()])
    }

    pub fn shared(buses: Vec<String>) -> Self {
        Self {
            buses,
            level_db: *crate::fader::FADER.start(),
            ..Self::default()
        }
    }

    pub fn targets(&self, bus: &str) -> bool {
        self.buses.iter().any(|b| b == bus)
    }

    pub fn primary(&self) -> &str {
        self.buses.first().map_or("", String::as_str)
    }

    pub fn is_shared(&self) -> bool {
        self.buses.len() > 1
    }

    pub fn label(&self, buses: &[Bus]) -> String {
        self.buses
            .iter()
            .map(|id| match Bus::position(buses, id) {
                Some(k) => buses[k].name.as_str(),
                None => id.as_str(),
            })
            .collect::<Vec<_>>()
            .join(" + ")
    }

    pub fn strip_label(&self, buses: &[Bus]) -> String {
        let first = self.primary();
        let name = match Bus::position(buses, first) {
            Some(k) => buses[k].name.as_str(),
            None => first,
        };
        if self.is_shared() {
            format!("+ {name}")
        } else {
            name.to_string()
        }
    }

    pub fn heard(&self) -> bool {
        !self.buses.is_empty() && !self.mute && !crate::fader::fader_silent(self.level_db)
    }
}

pub(super) fn first_bus() -> Vec<String> {
    vec![FIRST_BUS.to_string()]
}

pub(super) fn is_first_bus(outputs: &[String]) -> bool {
    outputs == [FIRST_BUS]
}

impl std::fmt::Display for TrackFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name())
    }
}

impl std::str::FromStr for TrackFormat {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Self::parse(s).ok_or_else(|| {
            format!("{s:?} is not a track format (mono, stereo, 5.1, adaptive_4, …)")
        })
    }
}

impl Serialize for TrackFormat {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackFormat {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for TrackFormat {
    fn schema_name() -> Cow<'static, str> {
        "TrackFormat".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let names: Vec<String> = Self::all().map(Self::name).collect();
        schemars::json_schema!({
            "type": "string",
            "description": "The channels of an audio track: `mono`, `stereo`, `lrc`, `lcr`, `lrcs`, `lcrs`, `quad`, `5.0`, `5.0_film`, `5.1`, `5.1_film`, `7.0`, `7.0_film`, `7.1`, `7.1_film`, or `adaptive_1` to `adaptive_36`.",
            "enum": names,
        })
    }
}

/// The format of an installed audio plugin.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    /// VST3 plugin (Windows, Linux, macOS).
    Vst3,
    /// Audio Unit plugin (macOS).
    Au,
    /// CLAP plugin (Linux, Windows, macOS).
    Clap,
}

impl PluginFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vst3 => "VST3",
            Self::Au => "AU",
            Self::Clap => "CLAP",
        }
    }
}

pub(crate) mod u32_map {
    use std::collections::BTreeMap;

    use serde::de::{Deserializer, Error, MapAccess, Visitor};
    use serde::ser::{SerializeMap, Serializer};

    pub(crate) fn serialize<S>(map: &BTreeMap<u32, f64>, s: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut m = s.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            m.serialize_entry(&k.to_string(), v)?;
        }
        m.end()
    }

    pub(crate) fn deserialize<'de, D>(d: D) -> Result<BTreeMap<u32, f64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = BTreeMap<u32, f64>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of parameter ids to numbers")
            }

            fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut out = BTreeMap::new();
                while let Some((k, v)) = access.next_entry::<String, f64>()? {
                    let id = k
                        .parse::<u32>()
                        .map_err(|_| A::Error::custom(format!("invalid parameter id {k:?}")))?;
                    out.insert(id, v);
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

/// An audio plugin on a clip or a track insert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioPlugin {
    /// Plugin format: `vst3`, `au` or `clap`.
    pub format: PluginFormat,
    /// Stable plugin identifier from the plugin catalog.
    pub id: String,
    /// Display name of the plugin.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Switch of the plugin. Off keeps its parameters and state.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// Parameter values keyed by the plugin's parameter id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "u32_map")]
    #[schemars(with = "BTreeMap<u32, f64>")]
    pub params: BTreeMap<u32, f64>,
    /// Opaque base64-encoded binary state saved by the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

impl AudioPlugin {
    pub fn new(format: PluginFormat, id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            format,
            id: id.into(),
            name: name.into(),
            on: true,
            params: BTreeMap::new(),
            state: None,
        }
    }

    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn heard(&self) -> bool {
        self.on && !self.id.is_empty()
    }
}

/// The effect on an insert of the Mixer strip of an audio track, with its
/// settings. Its own switch turns it on and off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Insert {
    /// Noise Reduction.
    NoiseReduction(NoiseReduction),
    /// The Reverb. It runs on a track of 1 or 2 channels.
    Reverb(Reverb),
    /// An installed audio plugin (VST3, Audio Unit or CLAP).
    Plugin(AudioPlugin),
}

/// An effect that an insert can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InsertEffect {
    /// Noise Reduction.
    NoiseReduction,
    /// The Reverb.
    Reverb,
    /// An installed audio plugin.
    Plugin,
}

impl Insert {
    pub fn first(effect: InsertEffect) -> Self {
        match effect {
            InsertEffect::NoiseReduction => Self::NoiseReduction(crate::noise_reduction::first()),
            InsertEffect::Reverb => Self::Reverb(crate::reverb::first()),
            InsertEffect::Plugin => Self::Plugin(AudioPlugin::new(PluginFormat::Vst3, "", "")),
        }
    }

    pub fn effect(&self) -> InsertEffect {
        match self {
            Self::NoiseReduction(_) => InsertEffect::NoiseReduction,
            Self::Reverb(_) => InsertEffect::Reverb,
            Self::Plugin(_) => InsertEffect::Plugin,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::NoiseReduction(_) => "Noise Reduction",
            Self::Reverb(_) => "Reverb",
            Self::Plugin(p) => p.display_name(),
        }
    }

    pub fn on(&self) -> bool {
        match self {
            Self::NoiseReduction(n) => n.on,
            Self::Reverb(r) => r.on,
            Self::Plugin(p) => p.on,
        }
    }

    pub fn switched(mut self, on: bool) -> Self {
        match &mut self {
            Self::NoiseReduction(n) => n.on = on,
            Self::Reverb(r) => r.on = on,
            Self::Plugin(p) => p.on = on,
        }
        self
    }

    pub fn heard(&self) -> bool {
        match self {
            Self::NoiseReduction(n) => n.heard(),
            Self::Reverb(r) => r.heard(),
            Self::Plugin(p) => p.heard(),
        }
    }

    pub fn problem(&self) -> Option<String> {
        match self {
            Self::NoiseReduction(n) => crate::noise_reduction::problem(n),
            Self::Reverb(r) => crate::reverb::problem(r),
            Self::Plugin(p) => crate::plugins::problem(p),
        }
    }
}

/// A track's ducking (decision D76): its sound dips by the Duck Amount
/// where any of its sources is active, with the same gain on every
/// channel. A value left out has its usual value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "R: Deserialize<'de>"))]
#[schemars(rename = "Duck")]
pub struct Duck<R = TrackId> {
    /// It dips the track. Off keeps the settings.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The audio tracks whose sound dips it (`A2`), never its own. A source
    /// counts only where it is heard: not muted, and soloed or Solo Safe
    /// while any track is soloed.
    #[serde(default)]
    pub sources: Vec<R>,
    /// The Duck Amount: how far it dips, in dB, from 0 to 18. 2.7 unless
    /// set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_db: Option<f64>,
    /// How long before a source starts the full dip is reached, in ms,
    /// from 0 to 500. 15 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead_ms: Option<f64>,
    /// The Rise Time: how long the gain takes to fall to the full dip, in
    /// ms, from 0 to 1000. 10 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_ms: Option<f64>,
    /// How long the full dip stays after a source stops, in ms, from 0 to
    /// 1000. A pause shorter than this keeps the dip. 150 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<f64>,
    /// The Recovery Time: how long the gain takes to come back after the
    /// hold, in ms, from 0 to 1000. 750 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_ms: Option<f64>,
    /// What makes a source active. `speech` unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect: Option<DuckDetect>,
    /// With `detect` `level`: a source is active where its peak, after its
    /// clip gain and fader, is at or above this many dBFS, from -96 to 0.
    /// -40.5 unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f64>,
}

impl<R> Default for Duck<R> {
    fn default() -> Self {
        Self {
            on: false,
            sources: Vec::new(),
            amount_db: None,
            lookahead_ms: None,
            rise_ms: None,
            hold_ms: None,
            recovery_ms: None,
            detect: None,
            threshold_db: None,
        }
    }
}

impl<R> Duck<R> {
    pub fn with_sources<T>(self, sources: Vec<T>) -> Duck<T> {
        Duck {
            on: self.on,
            sources,
            amount_db: self.amount_db,
            lookahead_ms: self.lookahead_ms,
            rise_ms: self.rise_ms,
            hold_ms: self.hold_ms,
            recovery_ms: self.recovery_ms,
            detect: self.detect,
            threshold_db: self.threshold_db,
        }
    }
}

/// What makes a ducking source active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuckDetect {
    /// Speech that the speech detector (Silero VAD, on the CPU) hears in
    /// it. Room noise, breaths and bumps don't dip the track.
    #[default]
    Speech,
    /// Sound at or above `threshold_db`.
    Level,
}

/// The audio part of a clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipAudio {
    /// Index into the media's audio streams.
    pub stream: u32,
    /// The channels of the stream that the clip holds, from 0, in order.
    /// Left out when it holds all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<u32>,
    /// The volume in dB, from -100 to 30, while the clip has no volume
    /// keyframes.
    pub gain_db: f64,
    /// The volume keyframes (decision D81), in the order of their frames,
    /// one at most on a frame. With them, the volume is their curve.
    /// Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gain_keys: Vec<Keyframe>,
    pub muted: bool,
    /// The pan, from -100 (all the way left) to 100 (all the way right),
    /// while the clip has no pan keyframes. Left out at 0, the middle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// The switch of the pan. Off keeps the pan, and the sound plays as at
    /// 0. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pan_on: bool,
    /// The pan keyframes, in the order of their frames, one at most on a
    /// frame. With them, the pan is their curve. Left out when the clip has
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan_keys: Vec<Keyframe>,
    /// The equalizer. Left out when the clip has none, as a new clip:
    /// then it is off, with the usual bands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equalizer: Option<Equalizer>,
    /// The Dialogue Leveler. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue_leveler: Option<DialogueLeveler>,
    /// The compressor. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<ClipCompressor>,
    /// Noise Reduction. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_reduction: Option<NoiseReduction>,
    /// The Reverb. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<Reverb>,
    /// Installed audio plugins on the clip, run in order. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<AudioPlugin>,
    /// Effects on its sound, carried from another editor. The clip volume
    /// is `gain_db` and `gain_keys`, and the pan is `pan`, `pan_on` and
    /// `pan_keys`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// Voice Isolation of the clip. A clip that has it off stays off, also
    /// when its track has it on. Left out, the clip follows its track's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolation>,
    /// The fade in at its start. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<SoundFade>,
    /// The fade out at its end. Left out when the clip has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<SoundFade>,
    /// Elastic Wave: how the sound keeps its pitch at a speed change, and
    /// whether the Audio page shows the speed keyframes on the clip. Left
    /// out when off.
    #[serde(default, skip_serializing_if = "ElasticWave::is_off")]
    pub elastic_wave: ElasticWave,
}

/// A fade at one end of a clip's sound: from silence at the edge of the
/// clip to the whole sound, along a curve. It is part of the clip, not a
/// transition. At an X-Point of 50, the gain at `t` of the way from the
/// silent end is `t` to the power of -X-Level/60.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoundFade {
    /// The length in frames from the edge of the clip, more than 0. It can
    /// have a part of a frame.
    pub frames: f64,
    /// X-Level: how high the curve goes at its X-Point, from -120 to -10.
    /// Left out at -60: with the X-Point at 50, a straight line.
    #[serde(default = "usual_x_level", skip_serializing_if = "is_usual_x_level")]
    pub x_level: f64,
    /// X-Point: where the curve has its X-Level, in percent of the fade
    /// from its left end, from 1 to 99. Left out at 50.
    #[serde(default = "usual_x_point", skip_serializing_if = "is_usual_x_point")]
    pub x_point: f64,
}

pub const USUAL_X_LEVEL: f64 = -60.0;

pub const USUAL_X_POINT: f64 = 50.0;

fn usual_x_level() -> f64 {
    USUAL_X_LEVEL
}

fn is_usual_x_level(v: &f64) -> bool {
    *v == USUAL_X_LEVEL
}

fn usual_x_point() -> f64 {
    USUAL_X_POINT
}

fn is_usual_x_point(v: &f64) -> bool {
    *v == USUAL_X_POINT
}

/// An equalizer: six bands, one after the other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Equalizer {
    /// The switch. Off keeps the bands.
    pub on: bool,
    /// Bands 1 to 6, from the low end to the high end.
    pub bands: [EqBand; 6],
}

/// The equalizer of a track: six bands, one after the other, with one
/// response curve for all of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackEqualizer {
    /// The switch. Off keeps the bands.
    pub on: bool,
    /// The response curve of the bands.
    pub r#type: EqType,
    /// Bands 1 to 6, from the low end to the high end.
    pub bands: [EqBand; 6],
    /// The slope of band 1 as a `hi_pass` filter, in dB per octave: 6, 12,
    /// 18 or 24.
    pub hi_pass_slope: u32,
    /// The slope of band 6 as a `lo_pass` filter, in dB per octave: 6, 12,
    /// 18 or 24.
    pub lo_pass_slope: u32,
    /// The Gain after the bands, in dB, from -20 to 20, at all frequencies.
    /// Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_db: f64,
}

/// The response curve of a track equalizer: `earth`, the native one, or one
/// of three classic mixing desks. A new track equalizer has `fire`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqType {
    Earth,
    Air,
    Ice,
    Fire,
}

/// One band of an equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EqBand {
    /// The switch of this band. Off keeps its values.
    pub on: bool,
    /// Its filter.
    pub kind: EqKind,
    /// Its frequency in Hz, from 20 to 22000.
    pub freq: f64,
    /// Its gain in dB: on a clip from -70 to 24, on a track from -20 to 20.
    /// Only `bell`, `lo_shelf` and `hi_shelf` use it.
    pub gain: f64,
    /// Its width: on a clip from 0.3 to 100, on a track from 0.3 to 10.3.
    /// `bell` uses it, and on a track of the `fire` type the shelves too.
    pub q: f64,
}

/// The filter of an equalizer band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqKind {
    Bell,
    LoShelf,
    HiShelf,
    Notch,
    HiPass,
    LoPass,
}

/// The Dialogue Leveler: it rides the level of dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DialogueLeveler {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// How far each of the three processes goes.
    pub preset: LevelerPreset,
    /// Rides loud dialogue down.
    pub reduce_loud: bool,
    /// Lifts soft dialogue.
    pub lift_soft: bool,
    /// Lowers the sound between the lines of dialogue.
    pub background_reduction: bool,
    /// The output gain in dB, from 0 to 6. Only with `reduce_loud` on.
    pub output_gain_db: f64,
}

/// The preset of a Dialogue Leveler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelerPreset {
    AllowWiderDynamics,
    OptimizeModerateLevels,
    MoreLiftForLowLevels,
    LiftSoftWhisperySources,
}

/// A compressor: it lowers the level above its threshold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Compressor {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The level above which it compresses, in dB, from -50 to 0.
    pub threshold_db: f64,
    /// The ratio of the input to the output, from 1.2 to 20.
    pub ratio: f64,
    /// How soft the curve is around the threshold, from 0 to 100. At 0,
    /// compression starts at the threshold. At 100, it starts about 10 dB
    /// below it and is full 10 dB above it.
    pub knee: f64,
    /// The share of the input in the result, from 0 to 100: 0 is all
    /// compressed sound, and 100 is the input alone.
    pub mix: f64,
    /// How fast it starts to compress, in ms, from 0.7 to 100.
    pub attack_ms: f64,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    pub hold_ms: f64,
    /// How fast it stops to compress, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// The compressor of a clip, with its own gain on the compressed sound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipCompressor {
    #[serde(flatten)]
    pub compressor: Compressor,
    /// The gain of the compressed sound before the mix, in dB, from 0 to
    /// 24.
    pub makeup_db: f64,
}

/// The Dynamics of a track: an expander or gate, a compressor and a
/// limiter, one after the other, then the make up gain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "S: Deserialize<'de>"))]
#[schemars(rename = "TrackDynamics")]
pub struct TrackDynamics<S = BusOrTrack> {
    /// The switch. Off keeps the settings.
    pub on: bool,
    pub expander: Expander,
    pub compressor: Compressor,
    pub limiter: Limiter,
    /// The gain after the modules, in dB, from 0 to 20.
    pub makeup_db: f64,
    /// The Sidechain of the Compressor. Left out when it is off with no
    /// source.
    #[serde(default, skip_serializing_if = "Sidechain::is_off")]
    pub sidechain: Sidechain<S>,
}

/// The Sidechain of a track's Compressor: the Compressor reads the sound of
/// another audio track instead of its own. The Expander or Gate and the
/// Limiter still read their own track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "S: Deserialize<'de>"))]
#[schemars(rename = "Sidechain")]
pub struct Sidechain<S = BusOrTrack> {
    /// On: the Compressor reads `source`. It needs a source. Left out when
    /// off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on: bool,
    /// The audio track that the Compressor reads (`A2`), never its own. It
    /// reads the clips of that track after their volume, and before the
    /// track's mute, fader and pan. Left out when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<S>,
}

impl<S> Default for Sidechain<S> {
    fn default() -> Self {
        Self {
            on: false,
            source: None,
        }
    }
}

impl<S> Sidechain<S> {
    pub(crate) fn is_off(&self) -> bool {
        !self.on && self.source.is_none()
    }

    pub fn source(&self) -> Option<&S> {
        self.source.as_ref().filter(|_| self.on)
    }

    pub fn with_source<T>(self, source: Option<T>) -> Sidechain<T> {
        Sidechain {
            on: self.on,
            source,
        }
    }
}

impl<S> TrackDynamics<S> {
    pub fn with_source<T>(self, source: Option<T>) -> TrackDynamics<T> {
        TrackDynamics {
            on: self.on,
            expander: self.expander,
            compressor: self.compressor,
            limiter: self.limiter,
            makeup_db: self.makeup_db,
            sidechain: self.sidechain.with_source(source),
        }
    }
}

/// Order of inserts (FX), Dynamics (DY) and equalizer (EQ) on an audio strip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectsOrder {
    /// FX, Dynamics, Equalizer (default).
    #[default]
    FxDyEq,
    /// FX, Equalizer, Dynamics.
    FxEqDy,
    /// Dynamics, Equalizer, FX.
    DyEqFx,
    /// Dynamics, FX, Equalizer.
    DyFxEq,
    /// Equalizer, Dynamics, FX.
    EqDyFx,
    /// Equalizer, FX, Dynamics.
    EqFxDy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripStage {
    Fx,
    Dy,
    Eq,
}

impl EffectsOrder {
    pub const ALL: [Self; 6] = [
        Self::FxDyEq,
        Self::FxEqDy,
        Self::DyEqFx,
        Self::DyFxEq,
        Self::EqDyFx,
        Self::EqFxDy,
    ];

    pub fn is_default(&self) -> bool {
        *self == Self::FxDyEq
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FxDyEq => "FX DY EQ",
            Self::FxEqDy => "FX EQ DY",
            Self::DyEqFx => "DY EQ FX",
            Self::DyFxEq => "DY FX EQ",
            Self::EqDyFx => "EQ DY FX",
            Self::EqFxDy => "EQ FX DY",
        }
    }

    pub fn stages(self) -> [StripStage; 3] {
        use StripStage::{Dy, Eq, Fx};
        match self {
            Self::FxDyEq => [Fx, Dy, Eq],
            Self::FxEqDy => [Fx, Eq, Dy],
            Self::DyEqFx => [Dy, Eq, Fx],
            Self::DyFxEq => [Dy, Fx, Eq],
            Self::EqDyFx => [Eq, Dy, Fx],
            Self::EqFxDy => [Eq, Fx, Dy],
        }
    }

    pub fn fx_before_dy(self) -> bool {
        matches!(self, Self::FxDyEq | Self::FxEqDy | Self::EqFxDy)
    }
}

/// A named preset of the Dynamics of a track. It sets every value but the
/// Sidechain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DynamicsPreset {
    /// Dialog - Basic.
    DialogBasic,
    /// Dialog - Compression.
    DialogCompression,
    /// Dialog leveler - Expander.
    DialogLevelerExpander,
    /// Dialog leveler - Full expander.
    DialogLevelerFullExpander,
    /// Dialog leveler - Soft knee.
    DialogLevelerSoftKnee,
    /// Music pumper.
    MusicPumper,
}

/// A named preset of the equalizer of a track. It sets the type Earth, the
/// switch on, the Gain and every band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqPreset {
    /// Dialog - Clean add hi end.
    DialogCleanAddHiEnd,
    /// Dialog - Female lav mic fixer.
    DialogFemaleLavMicFixer,
    /// Dialog - Male lav finisher.
    DialogMaleLavFinisher,
    /// Dialog - Male.
    DialogMale,
    /// General - Telephone effect.
    GeneralTelephoneEffect,
    /// Music Master - Top end Boost.
    MusicMasterTopEndBoost,
}

/// An expander or a gate: it lowers the level below its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expander {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// A gate: it lowers the level by 4 dB for each dB below the threshold.
    /// Off, an expander: by its ratio.
    pub gate: bool,
    /// The level below which it lowers the level, in dB, from -50 to 0.
    pub threshold_db: f64,
    /// The most that it lowers the level, in dB, from 0 to 60.
    pub range_db: f64,
    /// The expander's change of the output for each dB of the input below
    /// the threshold, in dB, from 1.1 to 3.
    pub ratio: f64,
    /// How fast it opens, in ms, from 0.5 to 100.
    pub attack_ms: f64,
    /// How long it stays open after the level falls, in ms, from 0 to 4000.
    pub hold_ms: f64,
    /// How fast it closes, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// A limiter: a compressor of ratio 20 above its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Limiter {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The level above which it limits, in dB, from -30 to 0.
    pub threshold_db: f64,
    /// How fast it starts to limit, in ms, from 0.7 to 30.
    pub attack_ms: f64,
    /// How long it keeps the reduction after the attack, in ms, from 0 to
    /// 4000.
    pub hold_ms: f64,
    /// How fast it stops to limit, in ms, from 50 to 4000.
    pub release_ms: f64,
}

/// Noise Reduction: it lowers the steady noise of the room and the hiss.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoiseReduction {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// How far above the noise a sound must be to stay, in dB, from 0 to
    /// 40. A higher value removes more.
    pub threshold_db: f64,
    /// How fast the noise profile follows a change, in ms, from 10 to 1000.
    pub attack_ms: f64,
    /// How much the noise profile is raised, in dB, from 0 to 12. A higher
    /// value removes more, also of the dialogue.
    pub sensitivity_db: f64,
    /// How much faster the signal profile is than the noise profile, from
    /// 1 to 10.
    pub ratio: f64,
    /// How much the result is smoothed across frequencies, in percent,
    /// from 0 to 100.
    pub frequency_smoothing: f64,
    /// Smooths the result over time.
    pub time_smoothing: bool,
    /// The share of the processed sound, in percent, from 0 to 100.
    pub dry_wet: f64,
    /// The gain before the mix with the dry sound, in dB, from -6 to 18.
    pub level_db: f64,
}

/// The Reverb: the sound in a room. Its output is the sum of three paths:
/// the direct sound, the early reflections from the walls, and the late
/// reverberation. The room is a box. The listener is at its center.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Reverb {
    /// The switch. Off keeps the settings.
    pub on: bool,
    /// The height of the room in m, from 2 to 10.
    pub room_height_m: f64,
    /// The length of the room in m, from 3 to 30.
    pub room_length_m: f64,
    /// The width of the room in m, from 4 to 40.
    pub room_width_m: f64,
    /// The time added before the reflections and the reverberation, in
    /// ms, from -200 to 200. The direct sound does not move.
    pub pre_delay_ms: f64,
    /// The decay time of the late reverberation, in ms, from 100 to 4000.
    pub reverb_time_ms: f64,
    /// The distance from the source to the listener, in m, from 0.01 to
    /// 30.
    pub distance_m: f64,
    /// How the decay time changes with the frequency, from 6 to 100. At
    /// 100 it is the same at all frequencies.
    pub brightness: f64,
    /// From 0 to 100. It does not change the sound.
    pub modulation: f64,
    /// The low shelf of the early reflections, in Hz, from 150 to 500.
    pub early_low_freq_hz: f64,
    /// The high shelf of the early reflections, in Hz, from 1000 to 16000.
    pub early_high_freq_hz: f64,
    /// The gain of the low shelf of the early reflections, in dB, from -18
    /// to 6.
    pub early_low_gain_db: f64,
    /// The gain of the high shelf of the early reflections, in dB, from -18
    /// to 6.
    pub early_high_gain_db: f64,
    /// The low shelf of the late reverberation, in Hz, from 150 to 500.
    pub late_low_freq_hz: f64,
    /// The high shelf of the late reverberation, in Hz, from 1000 to 16000.
    pub late_high_freq_hz: f64,
    /// The gain of the low shelf of the late reverberation, in dB, from -18
    /// to 6.
    pub late_low_gain_db: f64,
    /// The gain of the high shelf of the late reverberation, in dB, from
    /// -18 to 6.
    pub late_high_gain_db: f64,
    /// The share of the processed sound, in percent, from 0 to 100. At 0
    /// the sound does not change.
    pub dry_wet: f64,
    /// The level of the direct sound, in dB, from -42.4 to 6.02. -42.4 stands
    /// for minus infinity: the path is off.
    pub direct_db: f64,
    /// The level of the early reflections, in dB, from -42.4 to 6.02. -42.4
    /// stands for minus infinity: the path is off.
    pub early_db: f64,
    /// The level of the late reverberation, in dB, from -42.4 to 6.02. -42.4
    /// stands for minus infinity: the path is off.
    pub late_db: f64,
}

/// Voice Isolation: a switch and an Amount.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiceIsolation {
    /// The switch. Off keeps the Amount for the next time it goes on.
    pub on: bool,
    /// From 0 to 100: that much of the voice the model hears in the sound,
    /// mixed with the rest of the sound. At 0 the sound equals the source,
    /// and the model does not run.
    pub amount: f64,
}

impl VoiceIsolation {
    pub fn heard(self) -> Option<f64> {
        (self.on && self.amount > 0.0).then_some(self.amount)
    }
}

impl ClipAudio {
    pub fn of(stream: u32) -> Self {
        Self::of_track(&SoundTrack {
            stream,
            channels: Vec::new(),
            format: TrackFormat::Stereo,
        })
    }

    pub fn of_track(t: &SoundTrack) -> Self {
        Self {
            stream: t.stream,
            channels: t.channels.clone(),
            pan_on: true,
            elastic_wave: ElasticWave::Off,
            ..Self::default()
        }
    }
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
