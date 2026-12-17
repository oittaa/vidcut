use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::ClipId;
use crate::speech::SubtitleFormat;
use crate::time::{DurationSpec, RangeSpec, TimeSpec};
use vidcut_base::error::{Error, Result};

pub mod color;
pub mod metadata;
pub mod names;
pub mod notes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Mp4,
    Mov,
    Mkv,
    Webm,
    /// Audio-only containers.
    M4a,
    Mp3,
    Flac,
    Wav,
    Ogg,
    /// Image sequences: one file for each frame, without sound. The output
    /// `out.tif` gives `out00000000.tif` and so on. The number is the frame
    /// count of the record timecode, unless `video.first_frame` is set. With
    /// `per_clip`, it is the source frame.
    Tiff,
    Exr,
}

impl Container {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mov => "mov",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::M4a => "m4a",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Ogg => "ogg",
            Self::Tiff => "tif",
            Self::Exr => "exr",
        }
    }

    pub fn muxer(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mov => "mov",
            Self::Mkv => "matroska",
            Self::Webm => "webm",
            Self::M4a => "ipod",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Ogg => "ogg",
            Self::Tiff | Self::Exr => "null",
        }
    }

    pub fn subtitle_codec(self) -> Option<&'static str> {
        match self {
            Self::Mp4 | Self::Mov | Self::M4a => Some("mov_text"),
            Self::Mkv => Some("subrip"),
            Self::Webm => Some("webvtt"),
            Self::Mp3 | Self::Flac | Self::Wav | Self::Ogg | Self::Tiff | Self::Exr => None,
        }
    }

    pub fn audio_only(self) -> bool {
        matches!(
            self,
            Self::M4a | Self::Mp3 | Self::Flac | Self::Wav | Self::Ogg
        )
    }

    pub fn image_sequence(self) -> bool {
        matches!(self, Self::Tiff | Self::Exr)
    }

    pub fn takes_video(self, codec: VideoCodec) -> bool {
        use VideoCodec as V;
        match self {
            Self::Mp4 => matches!(codec, V::H264 | V::Hevc | V::Av1 | V::Vp9),
            Self::Mov => matches!(codec, V::H264 | V::Hevc | V::Prores | V::Dnxhr),
            Self::Mkv => !matches!(codec, V::Tiff | V::Exr),
            Self::Webm => matches!(codec, V::Vp9 | V::Av1),
            Self::Tiff => codec == V::Tiff,
            Self::Exr => codec == V::Exr,
            _ => false,
        }
    }

    fn takes_audio(self, codec: AudioCodec) -> bool {
        use AudioCodec as A;
        match self {
            Self::Mp4 => matches!(codec, A::Aac | A::Mp3 | A::Opus | A::Flac),
            Self::Mov => matches!(codec, A::Aac | A::PcmS16 | A::PcmS24),
            Self::Mkv => true,
            Self::Webm | Self::Ogg => matches!(codec, A::Opus),
            Self::M4a => matches!(codec, A::Aac),
            Self::Mp3 => matches!(codec, A::Mp3),
            Self::Flac => matches!(codec, A::Flac),
            Self::Wav => matches!(codec, A::PcmS16 | A::PcmS24),
            Self::Tiff | Self::Exr => false,
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "mp4" => Self::Mp4,
            "mov" => Self::Mov,
            "mkv" => Self::Mkv,
            "webm" => Self::Webm,
            "m4a" => Self::M4a,
            "mp3" => Self::Mp3,
            "flac" => Self::Flac,
            "wav" => Self::Wav,
            "ogg" | "opus" => Self::Ogg,
            "tif" | "tiff" => Self::Tiff,
            "exr" => Self::Exr,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
    Prores,
    Dnxhr,
    Tiff,
    Exr,
}

pub const TIFF_PROFILES: [&str; 8] = [
    "rgb8",
    "rgb16",
    "rgb8_packbits",
    "rgb16_packbits",
    "rgb8_lzw",
    "rgb16_lzw",
    "rgb8_deflate",
    "rgb16_deflate",
];

pub const EXR_PROFILES: [&str; 14] = [
    "half",
    "float",
    "half_rle",
    "float_rle",
    "half_zip1",
    "float_zip1",
    "half_zip16",
    "float_zip16",
    "half_piz",
    "float_piz",
    "half_dwaa",
    "float_dwaa",
    "half_dwab",
    "float_dwab",
];

pub const DWA_LEVEL: u32 = 45;
const DWA_LEVELS: std::ops::RangeInclusive<u32> = 0..=300;
pub const EXR_ZIP_LEVEL: u32 = 4;
pub const TIFF_ZIP_LEVEL: u32 = 5;
pub const ZIP_LEVELS: std::ops::RangeInclusive<u32> = 0..=9;

impl VideoCodec {
    pub const ALL: [Self; 8] = [
        Self::H264,
        Self::Hevc,
        Self::Av1,
        Self::Vp9,
        Self::Prores,
        Self::Dnxhr,
        Self::Tiff,
        Self::Exr,
    ];

    pub fn title(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
            VideoCodec::Vp9 => "VP9",
            VideoCodec::Prores => "ProRes",
            VideoCodec::Dnxhr => "DNxHR",
            VideoCodec::Tiff => "TIFF",
            VideoCodec::Exr => "OpenEXR",
        }
    }

    pub fn worst_quality(self) -> u32 {
        match self {
            VideoCodec::H264 | VideoCodec::Hevc => 51,
            _ => 63,
        }
    }

    pub fn fixed_profile(self) -> Option<&'static str> {
        match self {
            VideoCodec::Prores | VideoCodec::Dnxhr => Some("hq"),
            VideoCodec::Tiff => Some("rgb16"),
            VideoCodec::Exr => Some("half"),
            VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Av1 | VideoCodec::Vp9 => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodec {
    Aac,
    Opus,
    Mp3,
    Flac,
    PcmS16,
    PcmS24,
}

impl AudioCodec {
    pub const ALL: [Self; 6] = [
        Self::Aac,
        Self::Opus,
        Self::Mp3,
        Self::Flac,
        Self::PcmS16,
        Self::PcmS24,
    ];

    pub const fn default_bitrate(self) -> Option<u64> {
        match self {
            Self::Aac => Some(AAC_BITRATE),
            Self::Opus => Some(OPUS_BITRATE),
            Self::Mp3 => Some(MP3_BITRATE),
            Self::Flac | Self::PcmS16 | Self::PcmS24 => None,
        }
    }

    /// The sample rates an export with this codec takes, in Hz. None: any.
    pub const fn rates(self) -> Option<&'static [u32]> {
        match self {
            Self::Aac | Self::Mp3 => Some(&[44_100, 48_000]),
            Self::Opus => Some(&[48_000]),
            Self::Flac | Self::PcmS16 | Self::PcmS24 => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Aac => "aac",
            Self::Opus => "opus",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::PcmS16 => "pcm_s16",
            Self::PcmS24 => "pcm_s24",
        }
    }
}

/// The output's dynamic range (`video.hdr`, decision D44).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HdrMode {
    /// HDR when most of the shown picture is HDR and the codec can carry it
    /// (PQ, or HLG when all of it is HLG); otherwise SDR.
    #[default]
    Auto,
    /// SDR (BT.709): HDR pictures are tone-mapped.
    Sdr,
    /// HDR with the perceptual quantizer (BT.2100 PQ, HDR10).
    Pq,
    /// HDR with hybrid log-gamma (BT.2100 HLG).
    Hlg,
}

impl HdrMode {
    pub fn transfer(self) -> Option<crate::model::Hdr> {
        match self {
            Self::Pq => Some(crate::model::Hdr::Pq),
            Self::Hlg => Some(crate::model::Hdr::Hlg),
            Self::Auto | Self::Sdr => None,
        }
    }
}

/// HDR metadata an export writes (`video.hdr_metadata`, decision D46).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HdrMetadata {
    /// From the sources: the mastering display and content light levels
    /// (PQ output), HDR10+ when any picture has it (made for the frames
    /// without), and Dolby Vision when any picture has it (made for the
    /// frames without). With a grade or a LUT: the content light levels of
    /// the output frames.
    #[default]
    Auto,
    /// The mastering display and content light levels only.
    Static,
    /// Those, and HDR10+ kept from the sources' frames.
    Hdr10plus,
    /// Those, and Dolby Vision kept from the sources' frames (HEVC and AV1).
    DolbyVision,
    /// Those, HDR10+ and Dolby Vision.
    All,
    /// None.
    None,
}

/// Enable Flat Pass: which clips render with no grade.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlatPass {
    /// Each clip renders with its grade.
    #[default]
    Off,
    /// With Clip Settings: a clip renders with no grade while its version
    /// in use has Enable Flat Pass.
    Clip,
    /// Always On: each clip renders with no grade.
    Always,
}

impl FlatPass {
    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

impl HdrMetadata {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn hdr10plus(self) -> bool {
        matches!(self, Self::Hdr10plus | Self::All)
    }

    pub fn dolby_vision(self) -> bool {
        matches!(self, Self::DolbyVision | Self::All)
    }
}

/// Where the HDR metadata of an export comes from (`video.hdr_values`,
/// decision D46).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HdrValues {
    /// From the sources, as `hdr_metadata`, `mastering_display` and
    /// `max_cll` say.
    #[default]
    Automatic,
    /// From `manual_hdr`: with `embed` on, PQ output gets its mastering
    /// display, content light levels and optional per-shot HDR10+; with it
    /// off, the export writes no HDR metadata. It writes no Dolby Vision.
    Manual,
}

impl HdrValues {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The primaries of the mastering display that `manual_hdr` gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MasteringPrimaries {
    /// Those of the output colors: BT.2020.
    #[default]
    Output,
    /// P3 with a D65 white.
    P3,
}

/// Mastering display preset from the Dolby Vision display list (`manual_hdr.dolby_vision_display`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum DolbyVisionDisplay {
    /// 4000 cd/m², P3, D65 (min 0.005 cd/m²).
    #[serde(rename = "p3_4000")]
    P3_4000,
    /// 4000 cd/m², BT.2020, D65 (min 0.005 cd/m²).
    #[serde(rename = "bt2020_4000")]
    Bt2020_4000,
    /// 2000 cd/m², P3, D65 (min 0.0001 cd/m²).
    #[serde(rename = "p3_2000")]
    P3_2000,
    /// 2000 cd/m², BT.2020, D65 (min 0.0001 cd/m²).
    #[serde(rename = "bt2020_2000")]
    Bt2020_2000,
    /// 1000 cd/m², P3, D65 (min 0.0001 cd/m²).
    #[serde(rename = "p3_1000")]
    P3_1000,
    /// 1000 cd/m², BT.2020, D65 (min 0.0001 cd/m²).
    #[serde(rename = "bt2020_1000")]
    Bt2020_1000,
}

impl DolbyVisionDisplay {
    pub const ALL: [Self; 6] = [
        Self::P3_4000,
        Self::Bt2020_4000,
        Self::P3_2000,
        Self::Bt2020_2000,
        Self::P3_1000,
        Self::Bt2020_1000,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::P3_4000 => "4000-nit, P3, D65",
            Self::Bt2020_4000 => "4000-nit, BT.2020, D65",
            Self::P3_2000 => "2000-nit, P3, D65",
            Self::Bt2020_2000 => "2000-nit, BT.2020, D65",
            Self::P3_1000 => "1000-nit, P3, D65",
            Self::Bt2020_1000 => "1000-nit, BT.2020, D65",
        }
    }

    pub(crate) fn primaries(self) -> MasteringPrimaries {
        match self {
            Self::P3_4000 | Self::P3_2000 | Self::P3_1000 => MasteringPrimaries::P3,
            Self::Bt2020_4000 | Self::Bt2020_2000 | Self::Bt2020_1000 => MasteringPrimaries::Output,
        }
    }

    pub(crate) fn max_nits(self) -> u32 {
        match self {
            Self::P3_4000 | Self::Bt2020_4000 => 4000,
            Self::P3_2000 | Self::Bt2020_2000 => 2000,
            Self::P3_1000 | Self::Bt2020_1000 => 1000,
        }
    }

    pub(crate) fn min_nits(self) -> f64 {
        match self {
            Self::P3_4000 | Self::Bt2020_4000 => 0.005,
            Self::P3_2000 | Self::Bt2020_2000 | Self::P3_1000 | Self::Bt2020_1000 => 0.0001,
        }
    }
}

pub const MASTERING_PEAKS: std::ops::RangeInclusive<u32> = 100..=10_000;
pub const MASTERING_BLACKS: std::ops::RangeInclusive<f64> = 0.0001..=5.0;
pub const LIGHT_LEVELS: std::ops::RangeInclusive<u32> = 1..=10_000;

/// Typed HDR metadata (`video.manual_hdr`), for `hdr_values` `manual`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualHdr {
    /// Embed HDR10 Metadata: PQ output gets the mastering display and the
    /// content light levels below. Off, the export writes no HDR metadata.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub embed: bool,
    /// Mastering display preset from the Dolby Vision display list. When set,
    /// overrides `primaries`, `max_nits` and `min_nits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dolby_vision_display: Option<DolbyVisionDisplay>,
    /// Analyze each shot on the output frames and write one HDR10+ metadata
    /// set per shot (HEVC and AV1, PQ output).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr10plus: bool,
    /// The primaries of the mastering display. Unset: `output`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primaries: Option<MasteringPrimaries>,
    /// The peak luminance of the mastering display in cd/m², from 100 to
    /// 10000. A value past an end goes to that end. Unset: 4000.
    #[serde(
        default,
        deserialize_with = "typed_peak",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_nits: Option<u32>,
    /// The least luminance of the mastering display in cd/m², from 0.0001
    /// to 5. A value past an end goes to that end. Unset: 0.0001.
    #[serde(
        default,
        deserialize_with = "typed_black",
        skip_serializing_if = "Option::is_none"
    )]
    pub min_nits: Option<f64>,
    /// MaxCLL in cd/m², from 1 to 10000. A value past an end goes to that
    /// end. Unset: 1000.
    #[serde(
        default,
        deserialize_with = "typed_light",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_cll: Option<u32>,
    /// MaxFALL in cd/m², from 1 to 10000. A value past an end goes to that
    /// end, and a value above MaxCLL counts as MaxCLL. Unset: 400.
    #[serde(
        default,
        deserialize_with = "typed_light",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_fall: Option<u32>,
}

fn typed<'de, D: serde::Deserializer<'de>>(
    d: D,
    range: std::ops::RangeInclusive<f64>,
) -> std::result::Result<Option<f64>, D::Error> {
    match Option::<f64>::deserialize(d)? {
        Some(v) if !v.is_finite() => {
            Err(serde::de::Error::custom("a luminance is a finite number"))
        }
        v => Ok(v.map(|v| v.clamp(*range.start(), *range.end()))),
    }
}

fn whole(range: &std::ops::RangeInclusive<u32>) -> std::ops::RangeInclusive<f64> {
    f64::from(*range.start())..=f64::from(*range.end())
}

fn typed_peak<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<u32>, D::Error> {
    let v = typed(d, whole(&MASTERING_PEAKS))?;
    Ok(v.map(|v| v.round() as u32))
}

fn typed_black<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<f64>, D::Error> {
    typed(d, MASTERING_BLACKS)
}

fn typed_light<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<u32>, D::Error> {
    let v = typed(d, whole(&LIGHT_LEVELS))?;
    Ok(v.map(|v| v.round() as u32))
}

impl ManualHdr {
    const MAX_NITS: u32 = 4000;
    const MIN_NITS: f64 = 0.0001;
    const MAX_CLL: u32 = 1000;
    const MAX_FALL: u32 = 400;

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn primaries(&self) -> MasteringPrimaries {
        self.dolby_vision_display
            .map_or_else(|| self.primaries.unwrap_or_default(), |d| d.primaries())
    }

    pub fn max_nits(&self) -> u32 {
        self.dolby_vision_display.map_or_else(
            || {
                self.max_nits.map_or(Self::MAX_NITS, |v| {
                    v.clamp(*MASTERING_PEAKS.start(), *MASTERING_PEAKS.end())
                })
            },
            |d| d.max_nits(),
        )
    }

    pub fn min_nits(&self) -> f64 {
        self.dolby_vision_display.map_or_else(
            || {
                self.min_nits
                    .filter(|v| v.is_finite())
                    .map_or(Self::MIN_NITS, |v| {
                        v.clamp(*MASTERING_BLACKS.start(), *MASTERING_BLACKS.end())
                    })
            },
            |d| d.min_nits(),
        )
    }

    pub fn max_cll(&self) -> u32 {
        self.max_cll.map_or(Self::MAX_CLL, |v| {
            v.clamp(*LIGHT_LEVELS.start(), *LIGHT_LEVELS.end())
        })
    }

    pub fn max_fall(&self) -> u32 {
        self.max_fall
            .map_or(Self::MAX_FALL, |v| {
                v.clamp(*LIGHT_LEVELS.start(), *LIGHT_LEVELS.end())
            })
            .min(self.max_cll())
    }

    pub fn clamp_in_place(&mut self) -> Result<()> {
        if let Some(v) = self.min_nits {
            if !v.is_finite() {
                return Err(Error::usage("a luminance is a finite number"));
            }
            self.min_nits = Some(v.clamp(*MASTERING_BLACKS.start(), *MASTERING_BLACKS.end()));
        }
        self.max_nits = self
            .max_nits
            .map(|v| v.clamp(*MASTERING_PEAKS.start(), *MASTERING_PEAKS.end()));
        self.max_cll = self
            .max_cll
            .map(|v| v.clamp(*LIGHT_LEVELS.start(), *LIGHT_LEVELS.end()));
        self.max_fall = self
            .max_fall
            .map(|v| v.clamp(*LIGHT_LEVELS.start(), *LIGHT_LEVELS.end()));
        Ok(())
    }
}

/// Which encoder implementation to use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EncoderChoice {
    /// The encoder of the GPU in use (the preferences' `gpu.device`):
    /// NVENC on NVIDIA's, AMF on AMD's and QSV on Intel's (Windows), VAAPI
    /// (Linux), VideoToolbox (macOS); else the CPU's.
    #[default]
    Auto,
    Cpu,
    /// NVIDIA's.
    Nvenc,
    /// VA-API (Linux): AMD's and Intel's GPUs.
    Vaapi,
    /// AMD's AMF (Windows).
    Amf,
    /// Intel's Quick Sync Video, through oneVPL.
    Qsv,
    /// Apple's VideoToolbox (macOS).
    VideoToolbox,
    /// FFmpeg's Vulkan encoders on the GPU in use (FFmpeg 8.1 and later).
    /// Only ProRes proxies use it: exports don't.
    Vulkan,
}

impl EncoderChoice {
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Cpu,
        Self::Nvenc,
        Self::Vaapi,
        Self::Amf,
        Self::Qsv,
        Self::VideoToolbox,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "the CPU",
            Self::Nvenc => "NVENC",
            Self::Vaapi => "VAAPI",
            Self::Amf => "AMF",
            Self::Qsv => "QSV",
            Self::VideoToolbox => "VideoToolbox",
            Self::Vulkan => "Vulkan",
        }
    }

    pub fn gpu(self) -> bool {
        !matches!(self, Self::Auto | Self::Cpu)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoSettings {
    pub codec: VideoCodec,
    #[serde(default)]
    pub encoder: EncoderChoice,
    /// Constant-quality level (CRF/CQ/QP style: lower is better), unless
    /// `bitrate` is set: up to 51 for H.264 and HEVC, 63 for AV1 and VP9
    /// (more is taken as that).
    #[serde(default)]
    pub quality: Option<u32>,
    /// Target bitrate in bits per second.
    #[serde(default)]
    pub bitrate: Option<u64>,
    /// Encoder speed preset (e.g. `slow`, `p5`, `8`); default per encoder.
    #[serde(default)]
    pub speed: Option<String>,
    /// ProRes: proxy, lt, standard, hq, 4444, xq. DNxHR: lb, sq, hq, hqx, 444.
    /// TIFF: rgb8, rgb16 (the default), each also with `_packbits`, `_lzw` or
    /// `_deflate`; without one it has no compression. OpenEXR: half (the
    /// default), float, each also with `_rle`, `_zip1`, `_zip16`, `_piz`,
    /// `_dwaa` or `_dwab`; without one it has no compression. OpenEXR `_zip1`,
    /// `_zip16`, `_dwaa`, `_dwab` and TIFF `_deflate` take `compression_level`.
    #[serde(default)]
    pub profile: Option<String>,
    /// 8 or 10. Unset: 10 for HDR, and for SDR when most of the shown
    /// picture has 10 bits or more and the codec's 10 bits play widely
    /// (not H.264), else 8 (decision D44). The profile sets it for TIFF
    /// (8 or 16) and OpenEXR (16 or 32).
    #[serde(default)]
    pub bit_depth: Option<u8>,
    /// Output frame size, each side from 256 to 32768; the picture is fit
    /// inside and padded. Default: the project's. H.264 and HEVC round an odd
    /// side up, DNxHR but for 444 an odd width: a custom size fits into the
    /// rounded size, and the project's size scales as a whole picture to fit.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Dynamic range: `auto` (HDR when most of the shown picture is HDR and
    /// the codec carries it), `sdr` (BT.709, HDR sources tone-mapped), or
    /// HDR with `pq` or `hlg` (BT.2100: BT.2020 colors, 10 bits or more, HEVC,
    /// AV1, VP9, TIFF or OpenEXR; SDR sources show their white at 203 nits).
    /// Decision D44.
    #[serde(default)]
    pub hdr: HdrMode,
    /// 1 or 2. Two passes reach a target bitrate more closely: x264, x265,
    /// VP9 and SVT-AV1 (from FFmpeg 8.1) encode the range twice, the first
    /// time to measure; NVENC looks at each frame twice in one encode
    /// (`multipass`). They need `bitrate`. Unset: 2 with a bitrate, 1 with
    /// constant quality (decision D45). x264, x265, VP9 and SVT-AV1 make 1
    /// pass with `bypass_reencode`, and refuse 2: their two runs need the
    /// whole range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u8>,
    /// The first of two passes (x264, x265, VP9, SVT-AV1): `fast` (the
    /// default) or `full`, which costs more time for little. SVT-AV1 makes
    /// only its own fast first pass, and refuses `full`.
    #[serde(default, skip_serializing_if = "FirstPass::is_default")]
    pub first_pass: FirstPass,
    /// NVENC's first look at each frame when it makes two passes: at a
    /// `quarter` of the resolution (the default) or `full`.
    #[serde(default, skip_serializing_if = "Multipass::is_default")]
    pub multipass: Multipass,
    /// Frames NVENC looks ahead for rate control, 0 to 32 (0: none).
    /// Unset: 32 (decision D45).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead: Option<u32>,
    /// HDR metadata (decision D46): `auto` writes the mastering display and
    /// content light levels of the sources into PQ output, keeps HDR10+
    /// when any picture has it (made for the frames without), and Dolby
    /// Vision when any picture has it (made for the frames without). With a
    /// grade or a LUT, it takes nothing from the sources: PQ output gets the
    /// content light levels of its own frames. `static`, `hdr10plus`,
    /// `dolby_vision` and `all` say which; `none` writes none.
    #[serde(default, skip_serializing_if = "HdrMetadata::is_default")]
    pub hdr_metadata: HdrMetadata,
    /// The mastering display PQ output says it was made on, as x265 writes
    /// it: `G(x,y)B(x,y)R(x,y)WP(x,y)L(max,min)`, chromaticity in 1/50000,
    /// luminance in 1/10000 cd/m². Unset: from the sources, or none with a
    /// grade or a LUT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mastering_display: Option<String>,
    /// MaxCLL and MaxFALL in cd/m² (`1000,400`), or `measure`: measured
    /// in every picture shown. Unset: from the sources, measured where they
    /// say none. With a grade or a LUT, unset and `measure` measure the
    /// output frames before the encode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cll: Option<String>,
    /// Where the HDR metadata comes from: `automatic` (the default) takes it
    /// from the sources, `manual` from `manual_hdr`.
    #[serde(default, skip_serializing_if = "HdrValues::is_default")]
    pub hdr_values: HdrValues,
    /// The typed HDR metadata of `hdr_values` `manual`.
    #[serde(default, skip_serializing_if = "ManualHdr::is_default")]
    pub manual_hdr: ManualHdr,
    /// Export Alpha: the file holds the alpha of the timeline, and what shows
    /// nothing is transparent. Only ProRes with profile `4444` or `xq`, TIFF and
    /// OpenEXR have alpha. Off, the export composites over black and writes
    /// opaque frames.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha: bool,
    /// How a file with `alpha` holds its colors. OpenEXR takes only
    /// `premultiplied`.
    #[serde(default, skip_serializing_if = "AlphaOut::is_default")]
    pub alpha_mode: AlphaOut,
    /// The digits of the frame number in the name of a TIFF or OpenEXR file
    /// and of the frame count in per-clip names, from 1 to 18. Unset: 8. An
    /// export of one movie file refuses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename_digits: Option<u8>,
    /// The number of the first TIFF or OpenEXR file. With `per_clip`, each
    /// clip starts at it. Unset: the frame count of the record timecode, and
    /// with `per_clip` the source timecode of the clip's first frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_frame: Option<u32>,
    /// Compression Level for OpenEXR `_zip1` or `_zip16` (0 to 9, default 4;
    /// 0 uses 4), OpenEXR `_dwaa` or `_dwab` (0 to 300, default 45; higher
    /// gives a smaller file with more loss), or TIFF `_deflate` (0 to 9,
    /// default 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compression_level: Option<u32>,
    /// Bypass Re-encode When Possible: the file gets the packets of the
    /// source for the frames that the timeline does not change. The source
    /// must have the codec, profile, size, pixel layout and colors of the
    /// output, and play at normal speed. A copy starts at a frame that a
    /// decoder can start at (an IDR for H.264). The export encodes the frames
    /// before it, transitions, titles and effects. The copied frames keep the
    /// quality of the source: `quality` and `bitrate` apply only to the
    /// encoded frames.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bypass_reencode: bool,
    /// Use Proxy Media: export reads each clip's fresh proxy when one is on
    /// disk, and falls back to the original when none is. Off, exports always
    /// read the original media, even while the viewer plays proxies.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_proxy_media: bool,
    /// Enable Flat Pass: `clip` renders a clip with no grade while its
    /// version in use has Enable Flat Pass, and `always` renders each clip
    /// with no grade. Left out: `off`.
    #[serde(default, skip_serializing_if = "FlatPass::is_off")]
    pub flat_pass: FlatPass,
    /// Force debayer resolution to highest quality: Camera Raw clips decode
    /// at Full Res. during export regardless of the project or clip decode
    /// quality. Left out when on.
    #[serde(default = "is_true", skip_serializing_if = "is_on")]
    pub force_debayer_highest_quality: bool,
}

fn is_true() -> bool {
    true
}

fn is_on(v: &bool) -> bool {
    *v
}

impl VideoSettings {
    pub fn new(codec: VideoCodec, encoder: EncoderChoice) -> Self {
        Self {
            codec,
            encoder,
            quality: None,
            bitrate: None,
            speed: None,
            profile: None,
            bit_depth: None,
            width: None,
            height: None,
            hdr: HdrMode::default(),
            passes: None,
            first_pass: FirstPass::default(),
            multipass: Multipass::default(),
            lookahead: None,
            hdr_metadata: HdrMetadata::default(),
            mastering_display: None,
            max_cll: None,
            hdr_values: HdrValues::default(),
            manual_hdr: ManualHdr::default(),
            alpha: false,
            alpha_mode: AlphaOut::default(),
            filename_digits: None,
            first_frame: None,
            compression_level: None,
            bypass_reencode: false,
            use_proxy_media: false,
            flat_pass: FlatPass::Off,
            force_debayer_highest_quality: true,
        }
    }

    pub fn named_profile(&self) -> &str {
        (self.profile.as_deref())
            .or(self.codec.fixed_profile())
            .unwrap_or_default()
    }

    fn dwa(&self) -> bool {
        self.codec == VideoCodec::Exr
            && self
                .profile
                .as_deref()
                .is_some_and(|p| p.ends_with("_dwaa") || p.ends_with("_dwab"))
    }

    pub fn exr_zip(&self) -> bool {
        self.codec == VideoCodec::Exr
            && self
                .profile
                .as_deref()
                .is_some_and(|p| p.ends_with("_zip1") || p.ends_with("_zip16"))
    }

    pub fn tiff_deflate(&self) -> bool {
        self.codec == VideoCodec::Tiff
            && self
                .profile
                .as_deref()
                .is_some_and(|p| p.ends_with("_deflate"))
    }

    pub fn compression_levels(&self) -> Option<(u32, std::ops::RangeInclusive<u32>)> {
        if self.dwa() {
            Some((DWA_LEVEL, DWA_LEVELS))
        } else if self.exr_zip() {
            Some((EXR_ZIP_LEVEL, ZIP_LEVELS))
        } else if self.tiff_deflate() {
            Some((TIFF_ZIP_LEVEL, ZIP_LEVELS))
        } else {
            None
        }
    }

    pub fn holds_alpha(&self) -> bool {
        match self.codec {
            VideoCodec::Prores => matches!(self.profile.as_deref(), Some("4444" | "xq")),
            VideoCodec::Tiff | VideoCodec::Exr => true,
            _ => false,
        }
    }

    pub fn alpha_modes(&self) -> &'static [AlphaOut] {
        match self.codec {
            VideoCodec::Exr => &[AlphaOut::Premultiplied],
            _ => &AlphaOut::ALL,
        }
    }

    pub fn image_bits(&self) -> Option<u8> {
        let profile = self.profile.as_deref().unwrap_or_default();
        match self.codec {
            VideoCodec::Tiff if profile.starts_with("rgb8") => Some(8),
            VideoCodec::Exr if profile.starts_with("float") => Some(32),
            VideoCodec::Tiff | VideoCodec::Exr => Some(16),
            _ => None,
        }
    }

    fn asked_size(&self, timeline: (u32, u32)) -> (u32, u32) {
        (
            self.width.unwrap_or(timeline.0),
            self.height.unwrap_or(timeline.1),
        )
    }

    pub fn drawn_size(&self, timeline: (u32, u32)) -> (u32, u32) {
        let (w, h) = self.asked_size(timeline);
        let (tw, th) = (u64::from(timeline.0), u64::from(timeline.1));
        match self.width {
            None => timeline,
            Some(_) if u64::from(w) * th == u64::from(h) * tw => self.written_size(timeline),
            Some(_) => frame_drawn(timeline, self.written_size(timeline)),
        }
    }

    pub fn written_size(&self, timeline: (u32, u32)) -> (u32, u32) {
        let (w, h) = self.asked_size(timeline);
        match self.codec {
            VideoCodec::H264 | VideoCodec::Hevc => (w.next_multiple_of(2), h.next_multiple_of(2)),
            VideoCodec::Dnxhr if self.profile.as_deref() != Some("444") => {
                (w.next_multiple_of(2), h)
            }
            _ => (w, h),
        }
    }

    pub fn rounded(&self, timeline: (u32, u32)) -> Option<Rounded> {
        let (asked, written) = (self.asked_size(timeline), self.written_size(timeline));
        (asked != written).then(|| Rounded::for_codec(asked, written, self.codec))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rounded {
    pub asked: (u32, u32),
    pub written: (u32, u32),
    pub message: String,
}

impl Rounded {
    fn for_codec(asked: (u32, u32), written: (u32, u32), codec: VideoCodec) -> Self {
        let (a, b) = (size_words(asked), size_words(written));
        Self {
            asked,
            written,
            message: format!("{a} rounded up to {b} for {}", codec.title()),
        }
    }

    pub fn by_encoder(asked: (u32, u32), written: (u32, u32), encoder: &str) -> Self {
        let (a, b) = (size_words(asked), size_words(written));
        Self {
            asked,
            written,
            message: format!("{a} written as {b} by {encoder}"),
        }
    }
}

fn size_words((w, h): (u32, u32)) -> String {
    format!("{w}×{h}")
}

pub const MAX_LOOKAHEAD: u32 = 32;

pub const DEFAULT_LOOKAHEAD: u32 = 32;

/// How a file with alpha holds its colors (`video.alpha_mode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlphaOut {
    /// Each color is multiplied by its alpha.
    #[default]
    Premultiplied,
    /// Each color is as it is, apart from its alpha.
    Straight,
}

impl AlphaOut {
    pub(crate) const ALL: [Self; 2] = [Self::Premultiplied, Self::Straight];

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Premultiplied => "Premultiplied",
            Self::Straight => "Straight",
        }
    }
}

/// The first of two passes (`video.first_pass`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FirstPass {
    /// Faster settings for the measuring pass (x264's fast first pass,
    /// x265 without its slow first pass, VP9 at speed 4 or faster,
    /// SVT-AV1's own first pass).
    #[default]
    Fast,
    /// The second pass's settings.
    Full,
}

impl FirstPass {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// NVENC's first pass of two (`video.multipass`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Multipass {
    /// At a quarter of the resolution (NVENC's `qres`).
    #[default]
    Quarter,
    /// At full resolution (`fullres`).
    Full,
}

impl Multipass {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioSettings {
    pub codec: AudioCodec,
    /// Bits per second (lossy codecs). AAC takes 96000 to 320000.
    #[serde(default)]
    pub bitrate: Option<u64>,
    /// In Hz. Left out, the project's. AAC and MP3 take 44100 or 48000.
    /// Opus always exports at 48000.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// The Output Tracks: each is a bus of the open timeline as an audio
    /// stream of its own, in this order. Left out, one: `B1`. Only video
    /// formats hold more than one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<OutputTrack>,
    /// Bring each Output Track to this integrated loudness (LUFS, EBU
    /// R128): -14 for YouTube, -23 for broadcast. The export measures each
    /// track first, then applies one gain to it, held so true peaks stay at
    /// or below -1 dBTP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness: Option<f64>,
}

fn rate_list(ok: &[u32]) -> String {
    match ok {
        [only] => format!("must be {only}"),
        _ => {
            let ok: Vec<String> = ok.iter().map(u32::to_string).collect();
            format!("is not one of {}", ok.join(", "))
        }
    }
}

impl AudioSettings {
    /// The sample rate the export writes, in Hz, for a project at `project`.
    pub fn rate(&self, project: u32) -> u32 {
        match self.codec.rates() {
            Some(&[only]) => only,
            _ => self.sample_rate.unwrap_or(project),
        }
    }

    pub fn tracks(&self) -> std::borrow::Cow<'_, [OutputTrack]> {
        match self.tracks.is_empty() {
            true => std::borrow::Cow::Owned(vec![OutputTrack::first()]),
            false => std::borrow::Cow::Borrowed(&self.tracks),
        }
    }
}

/// An Output Track of an export: one bus as one audio stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputTrack {
    /// The bus of the open timeline (`B2`).
    pub bus: crate::model::BusId,
    /// Left out, the channels of the bus. Fewer channels give a downmix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// Apply `audio.loudness` to this output track. Usual: on.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub normalize: bool,
}

impl OutputTrack {
    pub fn first() -> Self {
        Self {
            bus: crate::model::FIRST_BUS,
            channels: None,
            normalize: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportSettings {
    pub container: Container,
    #[serde(default)]
    pub video: Option<VideoSettings>,
    #[serde(default)]
    pub audio: Option<AudioSettings>,
    /// 3 ms fades where audio is cut, so cuts don't click.
    #[serde(default = "yes")]
    pub declick: bool,
    /// Render Speed: the most frames that the export renders in a second.
    /// Left out: as fast as it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_speed: Option<std::num::NonZeroU32>,
}

fn yes() -> bool {
    true
}

fn is_yes(v: &bool) -> bool {
    *v
}

pub const FILENAME_DIGITS: u8 = 8;
pub const FILENAME_DIGIT_COUNTS: std::ops::RangeInclusive<u8> = 1..=18;

impl ExportSettings {
    fn frame_file_with(
        &self,
        output: &Path,
        number: i64,
        separator: &str,
        suffix: &str,
    ) -> PathBuf {
        let digits = self.video.as_ref().and_then(|v| v.filename_digits);
        let digits = usize::from(digits.unwrap_or(FILENAME_DIGITS));
        let mut name = output.file_stem().unwrap_or_default().to_os_string();
        name.push(format!("{separator}{number:0digits$}{suffix}."));
        match output.extension() {
            Some(ext) => name.push(ext),
            None => name.push(self.container.extension()),
        }
        output.with_file_name(name)
    }

    pub fn numbered_file(&self, output: &Path, numbering: &Numbering, number: i64) -> PathBuf {
        self.frame_file_with(output, number, numbering.separator, &numbering.suffix)
    }

    pub fn first_file(&self, output: &Path, numbering: &Numbering) -> PathBuf {
        match self.container.image_sequence() {
            true => self.numbered_file(output, numbering, numbering.first),
            false => output.to_path_buf(),
        }
    }

    pub fn first_number(&self, record_frame: i64) -> i64 {
        let first = self.video.as_ref().and_then(|v| v.first_frame);
        first.map_or(record_frame, i64::from)
    }

    pub fn numbering(&self, record_frame: i64, drop_frame: bool) -> Numbering {
        Numbering {
            first: self.first_number(record_frame),
            record: record_frame,
            drop_frame,
            timecode: true,
            separator: "",
            suffix: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbering {
    pub first: i64,
    pub record: i64,
    pub drop_frame: bool,
    pub timecode: bool,
    pub separator: &'static str,
    pub suffix: String,
}

/// Whether an additional output keeps burned-in overlays from output 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataBurnIn {
    /// Keep the same burn-in as output 1.
    #[default]
    SameAsProject,
    /// Omit burned-in overlays from this output.
    None,
}

impl DataBurnIn {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::SameAsProject
    }
}

/// One more file of a render: the frames of `output` in a format of its
/// own. It has the frame size, the frame rate and the range of `output`.
/// It has the `quality` of `output`, and its own encoder makes it. With a
/// `bitrate` on `output`, it has the default quality of its codec. It has
/// the audio of `output` when its format takes that codec, else no audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoreOutput {
    /// The format. The file has the name of `output` with the extension of
    /// this format.
    pub container: Container,
    /// As `video.codec`.
    pub codec: VideoCodec,
    /// As `video.encoder`.
    #[serde(default)]
    pub encoder: EncoderChoice,
    /// As `video.profile`: for ProRes, its type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// A folder for the file in the folder of `output`. Two outputs may not
    /// write the same file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Whether burned-in overlays apply to this output (`same_as_project` or
    /// `none`).
    #[serde(default, skip_serializing_if = "DataBurnIn::is_default")]
    pub data_burn_in: DataBurnIn,
}

impl Default for MoreOutput {
    fn default() -> Self {
        Self {
            container: Container::Mp4,
            codec: VideoCodec::H264,
            encoder: EncoderChoice::Auto,
            profile: None,
            folder: None,
            data_burn_in: DataBurnIn::SameAsProject,
        }
    }
}

impl MoreOutput {
    pub fn folder(&self) -> Option<&str> {
        self.folder
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
    }

    pub fn path(&self, output: &Path) -> PathBuf {
        let dir = output.parent().unwrap_or(Path::new(""));
        let dir = match self.folder() {
            Some(folder) => dir.join(folder),
            None => dir.to_path_buf(),
        };
        let mut name = output.file_stem().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(self.container.extension());
        dir.join(name)
    }

    pub fn check(&self) -> Result<()> {
        if let Some(folder) = &self.folder {
            let plain = Path::new(folder.trim())
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
            if !plain || folder.trim().is_empty() {
                return Err(Error::usage(format!(
                    "folder {folder:?} must be a folder name or a relative path, with no .."
                )));
            }
        }
        Ok(())
    }

    pub fn settings(&self, first: &ExportSettings) -> ExportSettings {
        let mut v = VideoSettings::new(self.codec, self.encoder);
        v.profile = self.profile.clone();
        if let Some(f) = &first.video {
            (v.width, v.height) = (f.width, f.height);
            v.use_proxy_media = f.use_proxy_media;
            v.flat_pass = f.flat_pass;
            if f.bitrate.is_none() {
                v.quality = f.quality;
            }
            if f.hdr == HdrMode::Sdr || color::carries_hdr(self.codec) {
                v.hdr = f.hdr;
            }
            let holds_dolby_vision = matches!(self.codec, VideoCodec::Hevc | VideoCodec::Av1);
            if v.image_bits().is_none() {
                v.mastering_display = f.mastering_display.clone();
                v.max_cll = f.max_cll.clone();
                v.hdr_values = f.hdr_values;
                v.manual_hdr = f.manual_hdr;
                if holds_dolby_vision || !f.hdr_metadata.dolby_vision() {
                    v.hdr_metadata = f.hdr_metadata;
                }
            } else if matches!(f.hdr_metadata, HdrMetadata::Auto | HdrMetadata::None) {
                v.hdr_metadata = f.hdr_metadata;
            }
            if f.alpha && v.holds_alpha() {
                v.alpha = true;
                v.alpha_mode = match v.alpha_modes().contains(&f.alpha_mode) {
                    true => f.alpha_mode,
                    false => v.alpha_modes()[0],
                };
            }
            if self.container.image_sequence() {
                v.filename_digits = f.filename_digits;
                v.first_frame = f.first_frame;
            }
        }
        let audio = (first.audio.clone()).filter(|a| self.container.takes_audio(a.codec));
        ExportSettings {
            container: self.container,
            video: Some(v),
            audio,
            declick: first.declick,
            render_speed: first.render_speed,
        }
    }
}

pub fn written_twice_in(
    output: &Path,
    subfolder: Option<&str>,
    more: &[MoreOutput],
) -> Option<PathBuf> {
    let key = |p: &Path| {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
    };
    let first = match subfolder.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sub) => {
            let dir = output.parent().unwrap_or(Path::new(""));
            let file = output.file_name().unwrap_or_default();
            dir.join(sub).join(file)
        }
        None => output.to_path_buf(),
    };
    let mut seen = vec![key(&first)];
    for m in more {
        let path = m.path(output);
        if seen.contains(&key(&path)) {
            return Some(path);
        }
        seen.push(key(&path));
    }
    None
}

pub fn estimated_size_bytes(
    settings: &ExportSettings,
    timeline: (u32, u32),
    fps: crate::time::Rational,
    frames: i64,
    sample_rate: u32,
    audio_channels: &[u16],
) -> u64 {
    if frames <= 0 {
        return 0;
    }
    let rate = fps.as_f64().max(1e-6);
    let secs = frames as f64 / rate;
    let video_bytes = match &settings.video {
        Some(v) => estimated_video_bytes(v, timeline, rate, frames, secs),
        None => 0.0,
    };
    let audio_bytes = match &settings.audio {
        Some(a) => estimated_audio_bytes(a, sample_rate, audio_channels, secs),
        None => 0.0,
    };
    let raw = video_bytes + audio_bytes;
    let total = if raw <= 0.0 {
        0.0
    } else if settings.container.image_sequence() {
        raw
    } else {
        raw * 1.005 + 4096.0
    };
    total.round().max(0.0) as u64
}

fn estimated_video_bytes(
    v: &VideoSettings,
    timeline: (u32, u32),
    fps: f64,
    frames: i64,
    secs: f64,
) -> f64 {
    let (w, h) = v.written_size(timeline);
    let pixels = f64::from(w) * f64::from(h);
    let area_scale = pixels / (1920.0 * 1080.0);
    let rate_scale = (fps / 24.0).max(0.01);
    match v.codec {
        VideoCodec::Tiff => {
            let channels = if v.alpha { 4.0 } else { 3.0 };
            let bpc = if v.image_bits() == Some(8) { 1.0 } else { 2.0 };
            let prof = v.named_profile();
            let factor = if prof.ends_with("_deflate") {
                0.50
            } else if prof.ends_with("_lzw") {
                0.60
            } else if prof.ends_with("_packbits") {
                0.85
            } else {
                1.0
            };
            (pixels * channels * bpc * factor + 512.0) * frames as f64
        }
        VideoCodec::Exr => {
            let channels = if v.alpha { 4.0 } else { 3.0 };
            let bpc = if v.image_bits() == Some(32) { 4.0 } else { 2.0 };
            let prof = v.named_profile();
            let factor = if prof.ends_with("_dwaa") || prof.ends_with("_dwab") {
                0.20
            } else if prof.ends_with("_piz") {
                0.50
            } else if prof.ends_with("_zip1") || prof.ends_with("_zip16") {
                0.55
            } else if prof.ends_with("_rle") {
                0.75
            } else {
                1.0
            };
            (pixels * channels * bpc * factor + 1024.0) * frames as f64
        }
        VideoCodec::Prores => {
            let base_bps = match v.named_profile() {
                "proxy" => 36_000_000.0,
                "lt" => 82_000_000.0,
                "standard" => 117_000_000.0,
                "4444" => {
                    if v.alpha {
                        330_000_000.0
                    } else {
                        264_000_000.0
                    }
                }
                "xq" => {
                    if v.alpha {
                        495_000_000.0
                    } else {
                        396_000_000.0
                    }
                }
                _ => 176_000_000.0,
            };
            base_bps * area_scale * rate_scale * secs / 8.0
        }
        VideoCodec::Dnxhr => {
            let base_bps = match v.named_profile() {
                "lb" => 36_000_000.0,
                "sq" => 115_000_000.0,
                "444" => 350_000_000.0,
                _ => 175_000_000.0,
            };
            base_bps * area_scale * rate_scale * secs / 8.0
        }
        VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Vp9 | VideoCodec::Av1 => {
            if let Some(bps) = v.bitrate {
                return bps as f64 * secs / 8.0;
            }
            let (ref_bps, ref_q) = match v.codec {
                VideoCodec::H264 => (12_000_000.0, 20.0),
                VideoCodec::Hevc => (8_000_000.0, 22.0),
                VideoCodec::Vp9 => (7_500_000.0, 28.0),
                VideoCodec::Av1 => (6_000_000.0, 28.0),
                _ => unreachable!(),
            };
            let q = v.quality.map_or(ref_q, f64::from);
            let q_scale = 2.0_f64.powf(((ref_q - q) / 6.0).clamp(-6.0, 4.0));
            let depth_scale = if v.bit_depth == Some(10) || v.hdr.transfer().is_some() {
                1.10
            } else {
                1.0
            };
            ref_bps * area_scale * rate_scale.powf(0.75) * q_scale * depth_scale * secs / 8.0
        }
    }
}

fn estimated_audio_bytes(
    a: &AudioSettings,
    sample_rate: u32,
    audio_channels: &[u16],
    secs: f64,
) -> f64 {
    let tracks: &[u16] = if audio_channels.is_empty() {
        &[2]
    } else {
        audio_channels
    };
    let sr = f64::from(a.rate(sample_rate).max(1));
    tracks
        .iter()
        .map(|&ch| {
            let ch = f64::from(ch.max(1));
            match a.codec {
                AudioCodec::PcmS16 => sr * ch * 2.0 * secs,
                AudioCodec::PcmS24 => sr * ch * 3.0 * secs,
                AudioCodec::Flac => sr * ch * 2.0 * 0.60 * secs,
                AudioCodec::Aac | AudioCodec::Opus | AudioCodec::Mp3 => {
                    let bps = a
                        .bitrate
                        .or_else(|| a.codec.default_bitrate())
                        .unwrap_or(AAC_BITRATE) as f64;
                    bps * secs / 8.0
                }
            }
        })
        .sum()
}

pub fn format_file_size(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else {
        format!("{:.2} MB", b / MIB)
    }
}

fn frame_drawn((tw, th): (u32, u32), (fw, fh): (u32, u32)) -> (u32, u32) {
    let (mut a, mut b) = (tw, th);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (uw, uh) = (tw / a, th / a);
    let n = fw.div_ceil(uw).min(fh.div_ceil(uh)).max(1);
    (n * uw, n * uh)
}

pub const AAC_BITRATE: u64 = 320_000;
pub const OPUS_BITRATE: u64 = 160_000;
pub const MP3_BITRATE: u64 = 320_000;
pub const AAC_BITRATES: std::ops::RangeInclusive<u64> = 96_000..=320_000;

#[derive(Debug, Clone, PartialEq)]
pub enum ExportOverride {
    Container(Container),
    Video(Option<Box<VideoSettings>>),
    Audio(Option<Box<AudioSettings>>),
    Declick(bool),
    RenderSpeed(Option<std::num::NonZeroU32>),
    VideoCodec(VideoCodec),
    VideoEncoder(EncoderChoice),
    VideoQuality(Option<u32>),
    VideoBitrate(Option<u64>),
    VideoSpeed(Option<String>),
    VideoProfile(Option<String>),
    VideoBitDepth(Option<u8>),
    VideoWidth(Option<u32>),
    VideoHeight(Option<u32>),
    VideoHdr(HdrMode),
    VideoPasses(Option<u8>),
    VideoFirstPass(FirstPass),
    VideoMultipass(Multipass),
    VideoLookahead(Option<u32>),
    VideoHdrMetadata(HdrMetadata),
    VideoMasteringDisplay(Option<String>),
    VideoMaxCll(Option<String>),
    VideoHdrValues(HdrValues),
    VideoManualHdr(ManualHdr),
    VideoManualHdrEmbed(bool),
    VideoManualHdrDolbyVisionDisplay(Option<DolbyVisionDisplay>),
    VideoManualHdrHdr10plus(bool),
    VideoManualHdrPrimaries(Option<MasteringPrimaries>),
    VideoManualHdrMaxNits(Option<u32>),
    VideoManualHdrMinNits(Option<f64>),
    VideoManualHdrMaxCll(Option<u32>),
    VideoManualHdrMaxFall(Option<u32>),
    VideoAlpha(bool),
    VideoAlphaMode(AlphaOut),
    VideoFilenameDigits(Option<u8>),
    VideoFirstFrame(Option<u32>),
    VideoCompressionLevel(Option<u32>),
    VideoBypassReencode(bool),
    VideoUseProxyMedia(bool),
    VideoFlatPass(FlatPass),
    VideoForceDebayerHighestQuality(bool),
    AudioCodec(AudioCodec),
    AudioBitrate(Option<u64>),
    AudioSampleRate(Option<u32>),
    AudioTracks(Vec<OutputTrack>),
    AudioLoudness(Option<f64>),
}

fn enum_name<T: Serialize>(v: &T) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    s.trim_matches('"').to_string()
}

fn json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

fn raw_text(s: &str, allow_number: bool) -> String {
    match serde_json::from_str::<Value>(s) {
        Err(_) => s.to_string(),
        Ok(Value::Number(_)) if allow_number => s.to_string(),
        Ok(_) => json_text(&s),
    }
}

fn opt_text<T>(v: &Option<T>, f: impl FnOnce(&T) -> String) -> String {
    match v {
        None => "null".to_string(),
        Some(x) => f(x),
    }
}

impl fmt::Display for ExportOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Container(c) => write!(f, "container={}", enum_name(c)),
            Self::Video(v) => write!(f, "video={}", opt_text(v, |v| json_text(v.as_ref()))),
            Self::Audio(a) => write!(f, "audio={}", opt_text(a, |a| json_text(a.as_ref()))),
            Self::Declick(b) => write!(f, "declick={b}"),
            Self::RenderSpeed(r) => write!(f, "render_speed={}", opt_text(r, |r| r.to_string())),
            Self::VideoCodec(c) => write!(f, "video.codec={}", enum_name(c)),
            Self::VideoEncoder(e) => write!(f, "video.encoder={}", enum_name(e)),
            Self::VideoQuality(q) => write!(f, "video.quality={}", opt_text(q, |q| q.to_string())),
            Self::VideoBitrate(b) => write!(f, "video.bitrate={}", opt_text(b, |b| b.to_string())),
            Self::VideoSpeed(s) => {
                write!(f, "video.speed={}", opt_text(s, |s| raw_text(s, false)))
            }
            Self::VideoProfile(p) => {
                write!(f, "video.profile={}", opt_text(p, |p| raw_text(p, true)))
            }
            Self::VideoBitDepth(d) => {
                write!(f, "video.bit_depth={}", opt_text(d, |d| d.to_string()))
            }
            Self::VideoWidth(w) => write!(f, "video.width={}", opt_text(w, |w| w.to_string())),
            Self::VideoHeight(h) => write!(f, "video.height={}", opt_text(h, |h| h.to_string())),
            Self::VideoHdr(h) => write!(f, "video.hdr={}", enum_name(h)),
            Self::VideoPasses(p) => write!(f, "video.passes={}", opt_text(p, |p| p.to_string())),
            Self::VideoFirstPass(p) => write!(f, "video.first_pass={}", enum_name(p)),
            Self::VideoMultipass(m) => write!(f, "video.multipass={}", enum_name(m)),
            Self::VideoLookahead(l) => {
                write!(f, "video.lookahead={}", opt_text(l, |l| l.to_string()))
            }
            Self::VideoHdrMetadata(m) => write!(f, "video.hdr_metadata={}", enum_name(m)),
            Self::VideoMasteringDisplay(m) => write!(
                f,
                "video.mastering_display={}",
                opt_text(m, |m| raw_text(m, false))
            ),
            Self::VideoMaxCll(m) => {
                write!(f, "video.max_cll={}", opt_text(m, |m| raw_text(m, false)))
            }
            Self::VideoHdrValues(v) => write!(f, "video.hdr_values={}", enum_name(v)),
            Self::VideoManualHdr(m) => write!(f, "video.manual_hdr={}", json_text(m)),
            Self::VideoManualHdrEmbed(b) => write!(f, "video.manual_hdr.embed={b}"),
            Self::VideoManualHdrDolbyVisionDisplay(d) => write!(
                f,
                "video.manual_hdr.dolby_vision_display={}",
                opt_text(d, enum_name)
            ),
            Self::VideoManualHdrHdr10plus(b) => write!(f, "video.manual_hdr.hdr10plus={b}"),
            Self::VideoManualHdrPrimaries(p) => {
                write!(f, "video.manual_hdr.primaries={}", opt_text(p, enum_name))
            }
            Self::VideoManualHdrMaxNits(n) => write!(
                f,
                "video.manual_hdr.max_nits={}",
                opt_text(n, |n| n.to_string())
            ),
            Self::VideoManualHdrMinNits(n) => {
                write!(f, "video.manual_hdr.min_nits={}", opt_text(n, json_text))
            }
            Self::VideoManualHdrMaxCll(n) => write!(
                f,
                "video.manual_hdr.max_cll={}",
                opt_text(n, |n| n.to_string())
            ),
            Self::VideoManualHdrMaxFall(n) => write!(
                f,
                "video.manual_hdr.max_fall={}",
                opt_text(n, |n| n.to_string())
            ),
            Self::VideoAlpha(b) => write!(f, "video.alpha={b}"),
            Self::VideoAlphaMode(m) => write!(f, "video.alpha_mode={}", enum_name(m)),
            Self::VideoFilenameDigits(d) => write!(
                f,
                "video.filename_digits={}",
                opt_text(d, |d| d.to_string())
            ),
            Self::VideoFirstFrame(n) => {
                write!(f, "video.first_frame={}", opt_text(n, |n| n.to_string()))
            }
            Self::VideoCompressionLevel(c) => write!(
                f,
                "video.compression_level={}",
                opt_text(c, |c| c.to_string())
            ),
            Self::VideoBypassReencode(b) => write!(f, "video.bypass_reencode={b}"),
            Self::VideoUseProxyMedia(b) => write!(f, "video.use_proxy_media={b}"),
            Self::VideoFlatPass(p) => write!(f, "video.flat_pass={}", enum_name(p)),
            Self::VideoForceDebayerHighestQuality(b) => {
                write!(f, "video.force_debayer_highest_quality={b}")
            }
            Self::AudioCodec(c) => write!(f, "audio.codec={}", enum_name(c)),
            Self::AudioBitrate(b) => write!(f, "audio.bitrate={}", opt_text(b, |b| b.to_string())),
            Self::AudioSampleRate(r) => {
                write!(f, "audio.sample_rate={}", opt_text(r, |r| r.to_string()))
            }
            Self::AudioTracks(t) => write!(f, "audio.tracks={}", json_text(t)),
            Self::AudioLoudness(l) => write!(f, "audio.loudness={}", opt_text(l, json_text)),
        }
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| Error::usage(format!("invalid --set: {e}")))
}

fn unknown_set_field(path: &str) -> Error {
    let detail = if !path.contains('.') {
        format!(
            "unknown field `{path}`, expected one of `container`, `video`, `audio`, `declick`, `render_speed`"
        )
    } else if let Some(field) = path.strip_prefix("video.manual_hdr.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `embed`, `dolby_vision_display`, `hdr10plus`, `primaries`, `max_nits`, `min_nits`, `max_cll`, `max_fall`"
        )
    } else if let Some(field) = path.strip_prefix("video.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `codec`, `encoder`, `quality`, `bitrate`, `speed`, `profile`, `bit_depth`, `width`, `height`, `hdr`, `passes`, `first_pass`, `multipass`, `lookahead`, `hdr_metadata`, `mastering_display`, `max_cll`, `hdr_values`, `manual_hdr`, `alpha`, `alpha_mode`, `filename_digits`, `first_frame`, `compression_level`, `bypass_reencode`, `use_proxy_media`, `flat_pass`, `force_debayer_highest_quality`"
        )
    } else if let Some(field) = path.strip_prefix("audio.")
        && !field.contains('.')
    {
        format!(
            "unknown field `{field}`, expected one of `codec`, `bitrate`, `sample_rate`, `tracks`, `loudness`"
        )
    } else {
        format!("unknown field `{path}`")
    };
    Error::usage(format!("invalid --set: {detail}"))
}

#[derive(Deserialize)]
struct PeakNits(#[serde(deserialize_with = "typed_peak")] Option<u32>);

#[derive(Deserialize)]
struct BlackNits(#[serde(deserialize_with = "typed_black")] Option<f64>);

#[derive(Deserialize)]
struct LightNits(#[serde(deserialize_with = "typed_light")] Option<u32>);

impl FromStr for ExportOverride {
    type Err = Error;

    fn from_str(set: &str) -> Result<Self> {
        let (path, raw) = set
            .split_once('=')
            .ok_or_else(|| Error::usage(format!("--set {set:?}: expected key=value")))?;
        let value = match serde_json::from_str(raw) {
            Ok(Value::Number(_)) if path == "video.profile" => Value::String(raw.to_string()),
            Ok(parsed) => parsed,
            Err(_) => Value::String(raw.to_string()),
        };
        if value.is_null() {
            return match path {
                "container" => Err(Error::usage("invalid --set: missing field `container`")),
                "video.codec" | "audio.codec" => {
                    Err(Error::usage("invalid --set: missing field `codec`"))
                }
                "video" => Ok(Self::Video(None)),
                "audio" => Ok(Self::Audio(None)),
                "declick" => Ok(Self::Declick(true)),
                "render_speed" => Ok(Self::RenderSpeed(None)),
                "video.encoder" => Ok(Self::VideoEncoder(EncoderChoice::Auto)),
                "video.quality" => Ok(Self::VideoQuality(None)),
                "video.bitrate" => Ok(Self::VideoBitrate(None)),
                "video.speed" => Ok(Self::VideoSpeed(None)),
                "video.profile" => Ok(Self::VideoProfile(None)),
                "video.bit_depth" => Ok(Self::VideoBitDepth(None)),
                "video.width" => Ok(Self::VideoWidth(None)),
                "video.height" => Ok(Self::VideoHeight(None)),
                "video.hdr" => Ok(Self::VideoHdr(HdrMode::default())),
                "video.passes" => Ok(Self::VideoPasses(None)),
                "video.first_pass" => Ok(Self::VideoFirstPass(FirstPass::default())),
                "video.multipass" => Ok(Self::VideoMultipass(Multipass::default())),
                "video.lookahead" => Ok(Self::VideoLookahead(None)),
                "video.hdr_metadata" => Ok(Self::VideoHdrMetadata(HdrMetadata::default())),
                "video.mastering_display" => Ok(Self::VideoMasteringDisplay(None)),
                "video.max_cll" => Ok(Self::VideoMaxCll(None)),
                "video.hdr_values" => Ok(Self::VideoHdrValues(HdrValues::default())),
                "video.manual_hdr" => Ok(Self::VideoManualHdr(ManualHdr::default())),
                "video.manual_hdr.embed" => Ok(Self::VideoManualHdrEmbed(false)),
                "video.manual_hdr.dolby_vision_display" => {
                    Ok(Self::VideoManualHdrDolbyVisionDisplay(None))
                }
                "video.manual_hdr.hdr10plus" => Ok(Self::VideoManualHdrHdr10plus(false)),
                "video.manual_hdr.primaries" => Ok(Self::VideoManualHdrPrimaries(None)),
                "video.manual_hdr.max_nits" => Ok(Self::VideoManualHdrMaxNits(None)),
                "video.manual_hdr.min_nits" => Ok(Self::VideoManualHdrMinNits(None)),
                "video.manual_hdr.max_cll" => Ok(Self::VideoManualHdrMaxCll(None)),
                "video.manual_hdr.max_fall" => Ok(Self::VideoManualHdrMaxFall(None)),
                "video.alpha" => Ok(Self::VideoAlpha(false)),
                "video.alpha_mode" => Ok(Self::VideoAlphaMode(AlphaOut::default())),
                "video.filename_digits" => Ok(Self::VideoFilenameDigits(None)),
                "video.first_frame" => Ok(Self::VideoFirstFrame(None)),
                "video.compression_level" => Ok(Self::VideoCompressionLevel(None)),
                "video.bypass_reencode" => Ok(Self::VideoBypassReencode(false)),
                "video.use_proxy_media" => Ok(Self::VideoUseProxyMedia(false)),
                "video.flat_pass" => Ok(Self::VideoFlatPass(FlatPass::Off)),
                "video.force_debayer_highest_quality" => {
                    Ok(Self::VideoForceDebayerHighestQuality(true))
                }
                "audio.bitrate" => Ok(Self::AudioBitrate(None)),
                "audio.sample_rate" => Ok(Self::AudioSampleRate(None)),
                "audio.tracks" => Ok(Self::AudioTracks(Vec::new())),
                "audio.loudness" => Ok(Self::AudioLoudness(None)),
                _ => Err(unknown_set_field(path)),
            };
        }
        match path {
            "container" => Ok(Self::Container(parse_json(value)?)),
            "video" => Ok(Self::Video(Some(Box::new(parse_json(value)?)))),
            "audio" => Ok(Self::Audio(Some(Box::new(parse_json(value)?)))),
            "declick" => Ok(Self::Declick(parse_json(value)?)),
            "render_speed" => Ok(Self::RenderSpeed(Some(parse_json(value)?))),
            "video.codec" => Ok(Self::VideoCodec(parse_json(value)?)),
            "video.encoder" => Ok(Self::VideoEncoder(parse_json(value)?)),
            "video.quality" => Ok(Self::VideoQuality(Some(parse_json(value)?))),
            "video.bitrate" => Ok(Self::VideoBitrate(Some(parse_json(value)?))),
            "video.speed" => Ok(Self::VideoSpeed(Some(parse_json(value)?))),
            "video.profile" => Ok(Self::VideoProfile(Some(parse_json(value)?))),
            "video.bit_depth" => Ok(Self::VideoBitDepth(Some(parse_json(value)?))),
            "video.width" => Ok(Self::VideoWidth(Some(parse_json(value)?))),
            "video.height" => Ok(Self::VideoHeight(Some(parse_json(value)?))),
            "video.hdr" => Ok(Self::VideoHdr(parse_json(value)?)),
            "video.passes" => Ok(Self::VideoPasses(Some(parse_json(value)?))),
            "video.first_pass" => Ok(Self::VideoFirstPass(parse_json(value)?)),
            "video.multipass" => Ok(Self::VideoMultipass(parse_json(value)?)),
            "video.lookahead" => Ok(Self::VideoLookahead(Some(parse_json(value)?))),
            "video.hdr_metadata" => Ok(Self::VideoHdrMetadata(parse_json(value)?)),
            "video.mastering_display" => Ok(Self::VideoMasteringDisplay(Some(parse_json(value)?))),
            "video.max_cll" => Ok(Self::VideoMaxCll(Some(parse_json(value)?))),
            "video.hdr_values" => Ok(Self::VideoHdrValues(parse_json(value)?)),
            "video.manual_hdr" => Ok(Self::VideoManualHdr(parse_json(value)?)),
            "video.manual_hdr.embed" => Ok(Self::VideoManualHdrEmbed(parse_json(value)?)),
            "video.manual_hdr.dolby_vision_display" => Ok(Self::VideoManualHdrDolbyVisionDisplay(
                Some(parse_json(value)?),
            )),
            "video.manual_hdr.hdr10plus" => Ok(Self::VideoManualHdrHdr10plus(parse_json(value)?)),
            "video.manual_hdr.primaries" => {
                Ok(Self::VideoManualHdrPrimaries(Some(parse_json(value)?)))
            }
            "video.manual_hdr.max_nits" => Ok(Self::VideoManualHdrMaxNits(
                parse_json::<PeakNits>(value)?.0,
            )),
            "video.manual_hdr.min_nits" => Ok(Self::VideoManualHdrMinNits(
                parse_json::<BlackNits>(value)?.0,
            )),
            "video.manual_hdr.max_cll" => Ok(Self::VideoManualHdrMaxCll(
                parse_json::<LightNits>(value)?.0,
            )),
            "video.manual_hdr.max_fall" => Ok(Self::VideoManualHdrMaxFall(
                parse_json::<LightNits>(value)?.0,
            )),
            "video.alpha" => Ok(Self::VideoAlpha(parse_json(value)?)),
            "video.alpha_mode" => Ok(Self::VideoAlphaMode(parse_json(value)?)),
            "video.filename_digits" => Ok(Self::VideoFilenameDigits(Some(parse_json(value)?))),
            "video.first_frame" => Ok(Self::VideoFirstFrame(Some(parse_json(value)?))),
            "video.compression_level" => Ok(Self::VideoCompressionLevel(Some(parse_json(value)?))),
            "video.bypass_reencode" => Ok(Self::VideoBypassReencode(parse_json(value)?)),
            "video.use_proxy_media" => Ok(Self::VideoUseProxyMedia(parse_json(value)?)),
            "video.flat_pass" => Ok(Self::VideoFlatPass(parse_json(value)?)),
            "video.force_debayer_highest_quality" => {
                Ok(Self::VideoForceDebayerHighestQuality(parse_json(value)?))
            }
            "audio.codec" => Ok(Self::AudioCodec(parse_json(value)?)),
            "audio.bitrate" => Ok(Self::AudioBitrate(Some(parse_json(value)?))),
            "audio.sample_rate" => Ok(Self::AudioSampleRate(Some(parse_json(value)?))),
            "audio.tracks" => Ok(Self::AudioTracks(parse_json(value)?)),
            "audio.loudness" => Ok(Self::AudioLoudness(Some(parse_json(value)?))),
            _ => Err(unknown_set_field(path)),
        }
    }
}

impl ExportOverride {
    pub fn check(&self) -> Result<()> {
        const MOST_EXACT: f64 = 9_007_199_254_740_992.0;
        let check_f64 = |v: f64| -> Result<()> {
            if !v.is_finite() {
                return Err(Error::usage(format!("non-finite number {v}")));
            }
            if v.abs() > MOST_EXACT {
                return Err(Error::usage(format!("the number {v} is too large")));
            }
            Ok(())
        };
        let check_u64 = |v: u64| -> Result<()> {
            if (v as f64) > MOST_EXACT {
                return Err(Error::usage(format!("the number {v} is too large")));
            }
            Ok(())
        };
        match self {
            Self::VideoManualHdrMinNits(Some(n)) | Self::AudioLoudness(Some(n)) => check_f64(*n),
            Self::VideoManualHdr(m) => m.min_nits.map_or(Ok(()), check_f64),
            Self::VideoBitrate(Some(b)) | Self::AudioBitrate(Some(b)) => check_u64(*b),
            Self::Video(Some(v)) => {
                if let Some(b) = v.bitrate {
                    check_u64(b)?;
                }
                v.manual_hdr.min_nits.map_or(Ok(()), check_f64)
            }
            Self::Audio(Some(a)) => {
                if let Some(b) = a.bitrate {
                    check_u64(b)?;
                }
                a.loudness.map_or(Ok(()), check_f64)
            }
            _ => Ok(()),
        }
    }

    pub fn clamp_hdr(&mut self) -> Result<()> {
        match self {
            Self::Video(Some(v)) => v.manual_hdr.clamp_in_place(),
            Self::VideoManualHdr(m) => m.clamp_in_place(),
            Self::VideoManualHdrMaxNits(Some(n)) => {
                *n = (*n).clamp(*MASTERING_PEAKS.start(), *MASTERING_PEAKS.end());
                Ok(())
            }
            Self::VideoManualHdrMinNits(Some(n)) => {
                if !n.is_finite() {
                    return Err(Error::usage("a luminance is a finite number"));
                }
                *n = n.clamp(*MASTERING_BLACKS.start(), *MASTERING_BLACKS.end());
                Ok(())
            }
            Self::VideoManualHdrMaxCll(Some(n)) | Self::VideoManualHdrMaxFall(Some(n)) => {
                *n = (*n).clamp(*LIGHT_LEVELS.start(), *LIGHT_LEVELS.end());
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl Serialize for ExportOverride {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.check().map_err(serde::ser::Error::custom)?;
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ExportOverride {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for ExportOverride {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ExportOverride".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        String::json_schema(generator)
    }
}

fn video_mut<'a>(next: &'a mut ExportSettings, missing: &mut bool) -> &'a mut VideoSettings {
    next.video.get_or_insert_with(|| {
        *missing = true;
        VideoSettings::new(VideoCodec::H264, EncoderChoice::Auto)
    })
}

fn audio_mut<'a>(next: &'a mut ExportSettings, missing: &mut bool) -> &'a mut AudioSettings {
    next.audio.get_or_insert_with(|| {
        *missing = true;
        AudioSettings {
            codec: AudioCodec::Aac,
            bitrate: None,
            sample_rate: None,
            tracks: Vec::new(),
            loudness: None,
        }
    })
}

pub fn apply_overrides(settings: &mut ExportSettings, sets: &[ExportOverride]) -> Result<()> {
    let mut next = settings.clone();
    let mut video_missing_codec = false;
    let mut audio_missing_codec = false;
    for set in sets {
        match set {
            ExportOverride::Container(c) => next.container = *c,
            ExportOverride::Video(v) => {
                next.video = v.as_deref().cloned();
                if let Some(v) = &mut next.video {
                    v.manual_hdr.clamp_in_place()?;
                }
                video_missing_codec = false;
            }
            ExportOverride::Audio(a) => {
                next.audio = a.as_deref().cloned();
                audio_missing_codec = false;
            }
            ExportOverride::Declick(b) => next.declick = *b,
            ExportOverride::RenderSpeed(r) => next.render_speed = *r,
            ExportOverride::VideoCodec(c) => {
                match &mut next.video {
                    Some(v) => v.codec = *c,
                    None => next.video = Some(VideoSettings::new(*c, EncoderChoice::Auto)),
                }
                video_missing_codec = false;
            }
            ExportOverride::VideoEncoder(e) => {
                video_mut(&mut next, &mut video_missing_codec).encoder = *e;
            }
            ExportOverride::VideoQuality(q) => {
                video_mut(&mut next, &mut video_missing_codec).quality = *q;
            }
            ExportOverride::VideoBitrate(b) => {
                video_mut(&mut next, &mut video_missing_codec).bitrate = *b;
            }
            ExportOverride::VideoSpeed(s) => {
                video_mut(&mut next, &mut video_missing_codec).speed = s.clone();
            }
            ExportOverride::VideoProfile(p) => {
                video_mut(&mut next, &mut video_missing_codec).profile = p.clone();
            }
            ExportOverride::VideoBitDepth(d) => {
                video_mut(&mut next, &mut video_missing_codec).bit_depth = *d;
            }
            ExportOverride::VideoWidth(w) => {
                video_mut(&mut next, &mut video_missing_codec).width = *w;
            }
            ExportOverride::VideoHeight(h) => {
                video_mut(&mut next, &mut video_missing_codec).height = *h;
            }
            ExportOverride::VideoHdr(h) => {
                video_mut(&mut next, &mut video_missing_codec).hdr = *h;
            }
            ExportOverride::VideoPasses(p) => {
                video_mut(&mut next, &mut video_missing_codec).passes = *p;
            }
            ExportOverride::VideoFirstPass(p) => {
                video_mut(&mut next, &mut video_missing_codec).first_pass = *p;
            }
            ExportOverride::VideoMultipass(m) => {
                video_mut(&mut next, &mut video_missing_codec).multipass = *m;
            }
            ExportOverride::VideoLookahead(l) => {
                video_mut(&mut next, &mut video_missing_codec).lookahead = *l;
            }
            ExportOverride::VideoHdrMetadata(m) => {
                video_mut(&mut next, &mut video_missing_codec).hdr_metadata = *m;
            }
            ExportOverride::VideoMasteringDisplay(m) => {
                video_mut(&mut next, &mut video_missing_codec).mastering_display = m.clone();
            }
            ExportOverride::VideoMaxCll(m) => {
                video_mut(&mut next, &mut video_missing_codec).max_cll = m.clone();
            }
            ExportOverride::VideoHdrValues(v) => {
                video_mut(&mut next, &mut video_missing_codec).hdr_values = *v;
            }
            ExportOverride::VideoManualHdr(m) => {
                let mut m = *m;
                m.clamp_in_place()?;
                video_mut(&mut next, &mut video_missing_codec).manual_hdr = m;
            }
            ExportOverride::VideoManualHdrEmbed(b) => {
                video_mut(&mut next, &mut video_missing_codec)
                    .manual_hdr
                    .embed = *b;
            }
            ExportOverride::VideoManualHdrDolbyVisionDisplay(d) => {
                video_mut(&mut next, &mut video_missing_codec)
                    .manual_hdr
                    .dolby_vision_display = *d;
            }
            ExportOverride::VideoManualHdrHdr10plus(b) => {
                video_mut(&mut next, &mut video_missing_codec)
                    .manual_hdr
                    .hdr10plus = *b;
            }
            ExportOverride::VideoManualHdrPrimaries(p) => {
                video_mut(&mut next, &mut video_missing_codec)
                    .manual_hdr
                    .primaries = *p;
            }
            ExportOverride::VideoManualHdrMaxNits(n) => {
                let m = &mut video_mut(&mut next, &mut video_missing_codec).manual_hdr;
                m.max_nits = *n;
                m.clamp_in_place()?;
            }
            ExportOverride::VideoManualHdrMinNits(n) => {
                let m = &mut video_mut(&mut next, &mut video_missing_codec).manual_hdr;
                m.min_nits = *n;
                m.clamp_in_place()?;
            }
            ExportOverride::VideoManualHdrMaxCll(n) => {
                let m = &mut video_mut(&mut next, &mut video_missing_codec).manual_hdr;
                m.max_cll = *n;
                m.clamp_in_place()?;
            }
            ExportOverride::VideoManualHdrMaxFall(n) => {
                let m = &mut video_mut(&mut next, &mut video_missing_codec).manual_hdr;
                m.max_fall = *n;
                m.clamp_in_place()?;
            }
            ExportOverride::VideoAlpha(b) => {
                video_mut(&mut next, &mut video_missing_codec).alpha = *b;
            }
            ExportOverride::VideoAlphaMode(m) => {
                video_mut(&mut next, &mut video_missing_codec).alpha_mode = *m;
            }
            ExportOverride::VideoFilenameDigits(d) => {
                video_mut(&mut next, &mut video_missing_codec).filename_digits = *d;
            }
            ExportOverride::VideoFirstFrame(n) => {
                video_mut(&mut next, &mut video_missing_codec).first_frame = *n;
            }
            ExportOverride::VideoCompressionLevel(c) => {
                video_mut(&mut next, &mut video_missing_codec).compression_level = *c;
            }
            ExportOverride::VideoBypassReencode(b) => {
                video_mut(&mut next, &mut video_missing_codec).bypass_reencode = *b;
            }
            ExportOverride::VideoUseProxyMedia(b) => {
                video_mut(&mut next, &mut video_missing_codec).use_proxy_media = *b;
            }
            ExportOverride::VideoFlatPass(p) => {
                video_mut(&mut next, &mut video_missing_codec).flat_pass = *p;
            }
            ExportOverride::VideoForceDebayerHighestQuality(b) => {
                video_mut(&mut next, &mut video_missing_codec).force_debayer_highest_quality = *b;
            }
            ExportOverride::AudioCodec(c) => {
                match &mut next.audio {
                    Some(a) => a.codec = *c,
                    None => {
                        next.audio = Some(AudioSettings {
                            codec: *c,
                            bitrate: None,
                            sample_rate: None,
                            tracks: Vec::new(),
                            loudness: None,
                        });
                    }
                }
                audio_missing_codec = false;
            }
            ExportOverride::AudioBitrate(b) => {
                audio_mut(&mut next, &mut audio_missing_codec).bitrate = *b;
            }
            ExportOverride::AudioSampleRate(r) => {
                audio_mut(&mut next, &mut audio_missing_codec).sample_rate = *r;
            }
            ExportOverride::AudioTracks(t) => {
                audio_mut(&mut next, &mut audio_missing_codec).tracks = t.clone();
            }
            ExportOverride::AudioLoudness(l) => {
                audio_mut(&mut next, &mut audio_missing_codec).loudness = *l;
            }
        }
    }
    if video_missing_codec || audio_missing_codec {
        return Err(Error::usage("invalid --set: missing field `codec`"));
    }
    *settings = next;
    Ok(())
}

fn validate_manual_hdr(v: &VideoSettings) -> Result<()> {
    let m = &v.manual_hdr;
    if m.min_nits.is_some_and(|n| !n.is_finite()) {
        return Err(Error::usage("a luminance is a finite number"));
    }
    if v.hdr_values == HdrValues::Automatic {
        return match m.is_default() {
            true => Ok(()),
            false => Err(Error::usage(
                "video.manual_hdr is for video.hdr_values manual",
            )),
        };
    }
    if v.hdr_metadata != HdrMetadata::Auto || v.mastering_display.is_some() || v.max_cll.is_some() {
        return Err(Error::usage(
            "video.hdr_values manual takes its values from video.manual_hdr, \
             not from hdr_metadata, mastering_display or max_cll",
        ));
    }
    Ok(())
}

pub fn validate(s: &ExportSettings) -> Result<()> {
    use crate::loudness::LOUDNESS;
    use AudioCodec as A;
    use Container as C;
    use VideoCodec as V;
    if let Some(l) = s.audio.as_ref().and_then(|a| a.loudness)
        && !LOUDNESS.contains(&l)
    {
        return Err(Error::usage(format!(
            "audio.loudness {l} LUFS is outside {}..{}",
            LOUDNESS.start(),
            LOUDNESS.end()
        )));
    }
    if let Some(a) = s.audio.as_ref().filter(|a| a.codec == A::Aac)
        && let Some(b) = a.bitrate.filter(|b| !AAC_BITRATES.contains(b))
    {
        return Err(Error::usage(format!(
            "audio.bitrate {b} is outside {}..{} for AAC",
            AAC_BITRATES.start(),
            AAC_BITRATES.end()
        )));
    }
    if let Some(a) = s.audio.as_ref()
        && let Some(ok) = a.codec.rates()
        && let Some(r) = a.sample_rate.filter(|r| !ok.contains(r))
    {
        return Err(Error::usage(format!(
            "audio.sample_rate {r} for {} {}",
            a.codec.name(),
            rate_list(ok)
        )));
    }
    if s.video.is_none() && s.audio.is_none() {
        return Err(Error::usage("export needs video or audio"));
    }
    if let Some(v) = &s.video {
        if !s.container.takes_video(v.codec) {
            return Err(Error::usage(format!(
                "{:?} video can't go in {}",
                v.codec,
                s.container.extension()
            )));
        }
        if v.encoder.gpu() && matches!(v.codec, V::Prores | V::Dnxhr | V::Tiff | V::Exr) {
            return Err(Error::usage(format!(
                "{:?} has no GPU encoder; use encoder cpu or auto",
                v.codec
            )));
        }
        let profiles: &[&str] = match v.codec {
            V::Prores => &["proxy", "lt", "standard", "hq", "4444", "xq"],
            V::Dnxhr => &["lb", "sq", "hq", "hqx", "444"],
            V::H264 => &["baseline", "main", "high"],
            V::Hevc => &["main", "main10"],
            V::Av1 | V::Vp9 => &[],
            V::Tiff => &TIFF_PROFILES,
            V::Exr => &EXR_PROFILES,
        };
        if let Some(p) = &v.profile
            && !profiles.contains(&p.as_str())
        {
            return Err(Error::usage(format!(
                "profile {p:?} for {:?}; choose from {profiles:?}",
                v.codec
            )));
        }
        if let Some(d) = v.bit_depth
            && d != 8
            && d != 10
            && v.image_bits().is_none()
        {
            return Err(Error::usage("bit_depth must be 8 or 10"));
        }
        if v.alpha && !v.holds_alpha() {
            return Err(Error::usage(
                "video.alpha needs a format with alpha: ProRes with profile 4444 or xq, TIFF \
                 or OpenEXR",
            ));
        }
        if v.alpha && !v.alpha_modes().contains(&v.alpha_mode) {
            return Err(Error::usage(
                "OpenEXR holds only premultiplied colors: set video.alpha_mode to premultiplied",
            ));
        }
        if v.bypass_reencode && s.container.image_sequence() {
            return Err(Error::usage(
                "video.bypass_reencode needs a video file: TIFF and OpenEXR frames are always \
                 encoded",
            ));
        }
        let fixed = match (v.codec, v.profile.as_deref()) {
            (V::Prores, _) | (V::Dnxhr, Some("hqx" | "444")) | (V::Hevc, Some("main10")) => {
                Some(10)
            }
            (V::Dnxhr, Some("lb" | "sq")) | (V::Hevc, Some("main")) => Some(8),
            _ => v.image_bits(),
        };
        if let (Some(d), Some(f)) = (v.bit_depth, fixed)
            && d != f
        {
            let what = match (v.codec, &v.profile) {
                (V::Prores, _) => "ProRes".to_string(),
                (c, Some(p)) => format!("{c:?} profile {p}"),
                (c, None) => format!("{c:?}"),
            };
            return Err(Error::usage(format!(
                "{what} is {f}-bit; bit_depth {d} can't be"
            )));
        }
        if v.hdr.transfer().is_some() {
            if !color::carries_hdr(v.codec) {
                return Err(Error::usage(format!(
                    "HDR needs HEVC, AV1, VP9, TIFF or OpenEXR, not {:?}",
                    v.codec
                )));
            }
            if v.bit_depth.or(fixed) == Some(8) {
                return Err(Error::usage("HDR needs 10 bits"));
            }
        }
        match v.passes {
            None | Some(1) => {}
            Some(2) if matches!(v.codec, V::Prores | V::Dnxhr | V::Tiff | V::Exr) => {
                return Err(Error::usage(format!(
                    "{:?} has no rate control to make two passes for",
                    v.codec
                )));
            }
            Some(2) if v.bitrate.is_none() => {
                return Err(Error::usage(
                    "two passes need a target bitrate (video.bitrate); with constant quality \
                     one pass gives the same quality",
                ));
            }
            Some(2) => {}
            Some(n) => return Err(Error::usage(format!("passes {n}: 1 or 2"))),
        }
        if let Some(m) = &v.mastering_display {
            metadata::parse_mastering(m)?;
        }
        if let Some(l) = v.max_cll.as_deref().filter(|l| *l != metadata::MEASURE) {
            metadata::parse_light(l)?;
        }
        validate_manual_hdr(v)?;
        if v.hdr_metadata.dolby_vision() && !matches!(v.codec, V::Hevc | V::Av1) {
            return Err(Error::usage("Dolby Vision needs HEVC or AV1"));
        }
        if !s.container.image_sequence() && v.first_frame.is_some() {
            return Err(Error::usage("video.first_frame is for TIFF and OpenEXR"));
        }
        if let Some(d) = v
            .filename_digits
            .filter(|d| !FILENAME_DIGIT_COUNTS.contains(d))
        {
            return Err(Error::usage(format!(
                "video.filename_digits {d} is outside {}..{}",
                FILENAME_DIGIT_COUNTS.start(),
                FILENAME_DIGIT_COUNTS.end()
            )));
        }
        if let Some(level) = v.compression_level {
            let Some((_, range)) = v.compression_levels() else {
                return Err(Error::usage(
                    "video.compression_level is for OpenEXR _zip1, _zip16, _dwaa, _dwab and TIFF _deflate",
                ));
            };
            if !range.contains(&level) {
                return Err(Error::usage(format!(
                    "video.compression_level {level} is outside {}..{}",
                    range.start(),
                    range.end()
                )));
            }
        }
        if v.image_bits().is_some()
            && (!matches!(v.hdr_metadata, HdrMetadata::Auto | HdrMetadata::None)
                || v.mastering_display.is_some()
                || v.max_cll.is_some()
                || v.hdr_values == HdrValues::Manual)
        {
            return Err(Error::usage("TIFF and OpenEXR hold no HDR metadata"));
        }
        if v.lookahead.is_some_and(|n| n > MAX_LOOKAHEAD) {
            return Err(Error::usage(format!(
                "lookahead is 0 to {MAX_LOOKAHEAD} frames"
            )));
        }
        if v.width.is_some() != v.height.is_some() {
            return Err(Error::usage("set both video.width and video.height"));
        }
        let (low, high) = crate::model::TIMELINE_SIDE;
        if [v.width, v.height]
            .into_iter()
            .flatten()
            .any(|side| !(low..=high).contains(&side))
        {
            return Err(Error::usage(format!(
                "output width and height are {low} to {high}"
            )));
        }
    } else if !s.container.audio_only() && !matches!(s.container, C::Mkv | C::Mov | C::Mp4) {
        return Err(Error::usage(format!(
            "{} needs video",
            s.container.extension()
        )));
    }
    if let Some(a) = &s.audio {
        if !s.container.takes_audio(a.codec) {
            return Err(Error::usage(format!(
                "{:?} audio can't go in {}",
                a.codec,
                s.container.extension()
            )));
        }
        let most = crate::model::Settings::MOST_CHANNELS;
        if (a.tracks.iter()).any(|t| t.channels.is_some_and(|c| !(1..=most).contains(&c))) {
            return Err(Error::usage(format!("audio channels must be 1..{most}")));
        }
        if a.tracks.len() > 1 && s.container.audio_only() {
            return Err(Error::usage(format!(
                ".{} files hold one audio stream: give one output track",
                s.container.extension()
            )));
        }
    } else if s.container.audio_only() {
        return Err(Error::usage(format!(
            "{} is an audio format; it needs audio settings",
            s.container.extension()
        )));
    }
    Ok(())
}

/// What to export and how.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExportParams {
    /// Output file; for `per_clip`, a directory. A timeline for other editors
    /// instead of media: `.otio` (the edit), `.otioz` (a zip bundle of the edit
    /// and its media) or `.otiod` (the same as a folder). `.tif` and `.exr`
    /// write one file for each frame: `out.tif` gives `out00000000.tif` and so on.
    pub output: PathBuf,
    /// Preset name (see `presets.list`). Default: from the output extension
    /// (`h264-master` settings for video, the matching `audio-*` preset for audio,
    /// `tiff` or `openexr` for frames).
    #[serde(default)]
    pub preset: Option<String>,
    /// Full settings instead of a preset.
    #[serde(default)]
    pub settings: Option<ExportSettings>,
    /// Overrides like `video.quality=20` or `audio.bitrate=192000`.
    /// `null` gives a field its default.
    #[serde(default)]
    pub set: Vec<ExportOverride>,
    /// Timeline range. Default: In–Out if both marks are set, else everything.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// One file per clip (in the range) instead of one file.
    #[serde(default)]
    pub per_clip: bool,
    /// With `per_clip`, only these clips, by id. Each has a frame in the
    /// range. Left out: each clip in the range.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipId>,
    /// With `per_clip`, only the clips of the video tracks that meet this
    /// filter, as the Thumbnail timeline shows them. A job keeps the clips
    /// that meet it at `render.add`, as `clips`. Not with `clips`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_filter: Option<crate::model::ClipFilter>,
    /// Leave the video out.
    #[serde(default)]
    pub audio_only: bool,
    /// Shortcut for `video.encoder`.
    #[serde(default)]
    pub encoder: Option<EncoderChoice>,
    /// Per-clip file name: text with `{source}` (the name of the clip's
    /// source file), `{index}`, `{index:03}`, `{name}`, `{clip}`, `{media}`
    /// and `%` metadata tags. Default: `{source}`. The frame count and
    /// `suffix` follow it.
    #[serde(default)]
    pub name: Option<String>,
    /// Name a single-clip export after the open timeline instead of the file
    /// name in `output`. Not with `per_clip`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_name: bool,
    /// Name each per-clip file after its source file, with no `name`,
    /// frame count or `suffix`. With an image sequence, writes
    /// `<source>.<digits>.<ext>`.
    #[serde(default)]
    pub source_names: bool,
    /// Text added to the file name (supports `%` metadata tags): before the
    /// extension of a movie, or after the frame number of an image sequence.
    /// With `per_clip`, ignored when `source_names` is on; a `unique` suffix
    /// goes after it for movies.
    #[serde(default)]
    pub suffix: Option<String>,
    /// Leave the frame count out of per-clip movie names. The count is the
    /// source timecode of the clip's first frame, in frames of the source,
    /// with `video.filename_digits` digits (8 when unset). A name that ends
    /// in a digit gets `_` before it. With an image sequence, frame numbers
    /// stay and each clip goes into an `Event__TTTT_CCCC` folder.
    #[serde(default)]
    pub no_frame_count: bool,
    /// Put the clip's track and its place on the track (`V1-0001`) before
    /// each per-clip name, or after its `suffix`. With an image sequence,
    /// both `prefix` and `suffix` put `V1-0001_` before the name so the
    /// frame digits stay at the end.
    #[serde(default)]
    pub unique: Option<UniqueAs>,
    /// A relative folder path for exported files inside the output folder
    /// (for output 1 in single-clip exports, or after `source_levels` and
    /// `separate_folders` with `per_clip`).
    #[serde(default)]
    pub subfolder: Option<String>,
    /// Render without timecode: omit the timecode track or header from the
    /// exported media.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_timecode: bool,
    /// Start timeline timecode at: override the start timecode of a
    /// single-clip export for its timecode track, header and image-sequence
    /// frame count. Not with `per_clip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc: Option<TimeSpec>,
    /// With `per_clip`: bake timeline effects into each exported clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_effects: bool,
    /// With `per_clip`: render each clip at the display resolution of its
    /// source media instead of the timeline resolution.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_resolution: bool,
    /// Put each per-clip file in a folder of its own: `Event__`, the number
    /// of its track and its place on the track, 4 digits each
    /// (`Event__0001_0002`). It goes in the `source_levels` folders. Not
    /// with `commercial`.
    #[serde(default)]
    pub separate_folders: bool,
    /// Use commercial workflow: with `per_clip`, each clip renders each
    /// version of the kind that it uses, but the versions with Render
    /// Disabled. The first of them goes where `per_clip` puts it. The next
    /// go into the folders `Ev0000.Alt01.FIRST_LAST`, `Ev0000.Alt02.FIRST_LAST`
    /// and so on, after `subfolder`. FIRST and LAST are the first and the
    /// last source frame count of the clip, 8 digits each.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commercial: bool,
    /// Alternative pass offset, with `commercial`: the files of `Alt01` move
    /// their frame count and their start timecode by this length, the files
    /// of `Alt02` by two times this length, and so on. Left out: no offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_offset: Option<DurationSpec>,
    /// With `commercial`: place each reel in a folder of its own
    /// (`DefaultReelNum` when a clip has no reel name).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reel_folders: bool,
    /// With `commercial`: put the files of each clip in a folder
    /// `FIRST_LAST`, in the `source_levels` folders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_folders: bool,
    /// With `commercial`: each folder of a version has the name of the
    /// version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub version_folders: bool,
    /// The number of folders of each clip's source path to make again in
    /// `output`. 0 makes none.
    #[serde(default)]
    pub source_levels: u32,
    /// How `source_levels` counts. Default: `tail`.
    #[serde(default)]
    pub levels_from: LevelsFrom,
    /// Replace existing output files.
    #[serde(default)]
    pub overwrite: bool,
    /// Return at once with a job id instead of waiting (running GUI only;
    /// see `jobs.*`).
    #[serde(default)]
    pub background: bool,
    /// The subtitle tracks (`S1`) that go out with the export, as
    /// `subtitles_as` says. Files beside media start at zero; beside a
    /// timeline file (`.otio`) they are in its timecode. Default: as files,
    /// none beside media and every track with cues beside a timeline file;
    /// as a stream or burned in, the shown track.
    #[serde(default)]
    pub subtitles: Option<Vec<crate::model::SubtitleTrackRef>>,
    /// How `subtitles` go out with media. Default: `file`.
    #[serde(default)]
    pub subtitles_as: Option<SubtitlesAs>,
    /// The subtitle files' format. Default: SRT.
    #[serde(default)]
    pub subtitle_format: Option<SubtitleFormat>,
    /// Download Voice Isolation's model and the AI upscalers' weights, each
    /// checked against its SHA-256, and let macOS download its
    /// super-resolution models, if the export needs them and this computer
    /// doesn't have them yet. Without them, the export is an error that says
    /// what would be downloaded.
    #[serde(default)]
    pub download: bool,
    /// More files that the same render writes, each in a format of its own.
    /// The first output is `output`. Not with `per_clip`,
    /// `video.bypass_reencode` or two passes of a CPU encoder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_outputs: Vec<crate::export::MoreOutput>,
}

impl ExportParams {
    pub fn new(output: PathBuf) -> Self {
        Self {
            output,
            ..Self::default()
        }
    }

    pub fn clamp_hdr(&mut self) -> Result<()> {
        if let Some(v) = self.settings.as_mut().and_then(|s| s.video.as_mut()) {
            v.manual_hdr.clamp_in_place()?;
        }
        for o in &mut self.set {
            o.clamp_hdr()?;
        }
        Ok(())
    }
}

/// Where `unique` puts the track and the place of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UniqueAs {
    /// `V1-0001_name`.
    Prefix,
    /// `name_V1-0001`.
    Suffix,
}

/// How `source_levels` counts the folders of a source path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelsFrom {
    /// The last folders: 1 keeps the folder that holds the file.
    #[default]
    Tail,
    /// The folders after the first levels of the path, with the drive as
    /// level 1: 1 keeps all the folders, 2 also drops the first folder.
    /// Only on a path with a drive letter.
    Head,
}

/// How subtitle tracks go out with an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitlesAs {
    /// A file beside the output for each track (`subtitle_format`).
    File,
    /// A subtitle stream in the output for each track: mov_text in MP4, MOV
    /// and M4A, SubRip in Matroska, WebVTT in WebM.
    Stream,
    /// One track drawn into the picture.
    Burn,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Copied {
    pub down: u64,
    pub down_bytes: u64,
    pub up: u64,
    pub up_bytes: u64,
}

pub fn bitrate_only(codec: VideoCodec, kind: EncoderChoice) -> bool {
    codec == VideoCodec::Vp9 && kind == EncoderChoice::Qsv
}

pub fn is_otio(output: &Path) -> bool {
    output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("otio"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreRefused {
    PerClip,
    NoVideo,
    Bypass,
    TwoRuns,
}

impl MoreRefused {
    pub fn message(self) -> &'static str {
        match self {
            Self::PerClip => "vidcut does not combine more_outputs with per_clip yet",
            Self::NoVideo => "more_outputs need the video of output",
            Self::Bypass => "vidcut does not combine more_outputs with video.bypass_reencode yet",
            Self::TwoRuns => "more_outputs need one run of the encoder: set video.passes to 1",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BusId;

    fn audio(codec: AudioCodec, kbps: Option<u64>) -> AudioSettings {
        AudioSettings {
            codec,
            bitrate: kbps.map(|k| k * 1000),
            sample_rate: None,
            tracks: Vec::new(),
            loudness: None,
        }
    }

    fn frames(container: Container, v: VideoSettings) -> ExportSettings {
        ExportSettings {
            container,
            video: Some(v),
            audio: None,
            declick: true,
            render_speed: None,
        }
    }

    fn exr(profile: &str, level: Option<u32>) -> ExportSettings {
        let mut v = VideoSettings::new(VideoCodec::Exr, EncoderChoice::Cpu);
        v.profile = Some(profile.to_string());
        v.compression_level = level;
        frames(Container::Exr, v)
    }

    fn wav_tracks(buses: &[BusId]) -> ExportSettings {
        ExportSettings {
            container: Container::Wav,
            video: None,
            audio: Some(AudioSettings {
                tracks: (buses.iter())
                    .map(|&bus| OutputTrack {
                        bus,
                        channels: None,
                        normalize: true,
                    })
                    .collect(),
                ..audio(AudioCodec::PcmS16, None)
            }),
            declick: true,
            render_speed: None,
        }
    }

    #[test]
    fn an_audio_file_holds_one_output_track() {
        let e = validate(&wav_tracks(&[BusId::new(1), BusId::new(2)])).unwrap_err();
        assert_eq!(
            e.to_string(),
            ".wav files hold one audio stream: give one output track"
        );
    }

    #[test]
    fn left_out_output_tracks_are_bus_1() {
        let tracks = audio(AudioCodec::Aac, None).tracks().into_owned();
        assert_eq!(
            tracks,
            [OutputTrack {
                bus: BusId::new(1),
                channels: None,
                normalize: true,
            }]
        );
    }

    fn tiff(profile: &str, level: Option<u32>) -> ExportSettings {
        let mut v = VideoSettings::new(VideoCodec::Tiff, EncoderChoice::Cpu);
        v.profile = Some(profile.to_string());
        v.compression_level = level;
        frames(Container::Tiff, v)
    }

    #[test]
    fn a_dwab_level_of_300_is_valid() {
        assert!(validate(&exr("float_dwab", Some(300))).is_ok());
    }

    #[test]
    fn a_dwaa_level_above_300_is_refused() {
        let e = validate(&exr("half_dwaa", Some(301))).unwrap_err();
        assert_eq!(
            e.to_string(),
            "video.compression_level 301 is outside 0..300"
        );
    }

    #[test]
    fn exr_zip_accepts_0_to_9_and_refuses_10() {
        assert!(validate(&exr("half_zip1", Some(0))).is_ok());
        assert!(validate(&exr("float_zip16", Some(9))).is_ok());
        let e = validate(&exr("half_zip16", Some(10))).unwrap_err();
        assert_eq!(e.to_string(), "video.compression_level 10 is outside 0..9");
    }

    #[test]
    fn tiff_deflate_accepts_0_to_9_and_refuses_10() {
        assert!(validate(&tiff("rgb8_deflate", Some(0))).is_ok());
        assert!(validate(&tiff("rgb16_deflate", Some(9))).is_ok());
        let e = validate(&tiff("rgb16_deflate", Some(10))).unwrap_err();
        assert_eq!(e.to_string(), "video.compression_level 10 is outside 0..9");
    }

    #[test]
    fn a_level_without_supported_compression_is_refused() {
        let exr_err = validate(&exr("half_piz", Some(45))).unwrap_err();
        assert_eq!(
            exr_err.to_string(),
            "video.compression_level is for OpenEXR _zip1, _zip16, _dwaa, _dwab and TIFF _deflate"
        );
        let tiff_err = validate(&tiff("rgb16_lzw", Some(5))).unwrap_err();
        assert_eq!(
            tiff_err.to_string(),
            "video.compression_level is for OpenEXR _zip1, _zip16, _dwaa, _dwab and TIFF _deflate"
        );
    }

    fn manual_hdr(values: HdrValues, m: ManualHdr) -> ExportSettings {
        let mut v = VideoSettings::new(VideoCodec::Hevc, EncoderChoice::Auto);
        v.bit_depth = Some(10);
        v.quality = Some(18);
        v.hdr_values = values;
        v.manual_hdr = m;
        ExportSettings {
            container: Container::Mov,
            video: Some(v),
            audio: Some(AudioSettings {
                codec: AudioCodec::Aac,
                bitrate: None,
                sample_rate: None,
                tracks: Vec::new(),
                loudness: None,
            }),
            declick: true,
            render_speed: None,
        }
    }

    #[test]
    fn a_typed_peak_past_an_end_goes_to_that_end() {
        let peak = |typed: serde_json::Value| {
            let m: ManualHdr =
                serde_json::from_value(serde_json::json!({ "max_nits": typed })).unwrap();
            m.max_nits()
        };
        assert_eq!(
            [peak(99999.into()), peak(1.into()), peak(0.into())],
            [10000, 100, 100]
        );
    }

    #[test]
    fn a_max_fall_above_max_cll_counts_as_max_cll() {
        let m = ManualHdr {
            max_cll: Some(300),
            ..ManualHdr::default()
        };
        assert_eq!(m.max_fall(), 300);
    }

    #[test]
    fn a_least_luminance_that_is_not_finite_is_refused() {
        let e = toml::from_str::<ManualHdr>("min_nits = inf").unwrap_err();
        assert_eq!(e.message(), "a luminance is a finite number");
    }

    #[test]
    fn manual_values_with_automatic_metadata_are_refused() {
        let m = ManualHdr {
            embed: true,
            ..ManualHdr::default()
        };
        let e = validate(&manual_hdr(HdrValues::Automatic, m)).unwrap_err();
        assert_eq!(
            e.to_string(),
            "video.manual_hdr is for video.hdr_values manual"
        );
    }

    #[test]
    fn use_proxy_media_defaults_to_false_and_skips_when_serializing() {
        let v = VideoSettings::new(VideoCodec::H264, EncoderChoice::Auto);
        assert!(!v.use_proxy_media);
        let serialized = serde_json::to_value(&v).unwrap();
        assert!(serialized.get("use_proxy_media").is_none());
    }

    #[test]
    fn override_sets_use_proxy_media_and_allows_image_sequences() {
        let mut s = ExportSettings {
            container: Container::Tiff,
            video: Some(VideoSettings::new(VideoCodec::Tiff, EncoderChoice::Auto)),
            audio: None,
            declick: true,
            render_speed: None,
        };
        apply_overrides(&mut s, &["video.use_proxy_media=true".parse().unwrap()]).unwrap();
        assert!(s.video.as_ref().unwrap().use_proxy_media);
        assert!(validate(&s).is_ok());
    }

    #[test]
    fn written_twice_in_separates_single_clip_subfolder_from_more_outputs() {
        let base = Path::new("renders/out.mp4");
        let plain = [MoreOutput {
            container: Container::Mp4,
            codec: VideoCodec::H264,
            encoder: EncoderChoice::Auto,
            profile: None,
            folder: None,
            data_burn_in: DataBurnIn::SameAsProject,
        }];
        assert_eq!(written_twice_in(base, Some("sub_a/sub_b"), &plain), None);
        let same = [MoreOutput {
            folder: Some("sub_a/sub_b".into()),
            ..plain[0].clone()
        }];
        assert_eq!(
            written_twice_in(base, Some("sub_a/sub_b"), &same),
            Some(PathBuf::from("renders/sub_a/sub_b/out.mp4"))
        );
    }

    #[test]
    fn numbered_file_places_separator_before_digits_and_suffix_after_digits() {
        let mut s = ExportSettings {
            container: Container::Exr,
            video: Some(VideoSettings::new(VideoCodec::Exr, EncoderChoice::Auto)),
            audio: None,
            declick: true,
            render_speed: None,
        };
        s.video.as_mut().unwrap().filename_digits = Some(4);
        let mut n = s.numbering(86400, false);
        n.suffix = "_v2".into();
        assert_eq!(
            s.numbered_file(Path::new("renders/stem.exr"), &n, 86400),
            PathBuf::from("renders/stem86400_v2.exr")
        );
        n.separator = "_";
        assert_eq!(
            s.numbered_file(Path::new("renders/stem1.exr"), &n, 1),
            PathBuf::from("renders/stem1_0001_v2.exr")
        );
        n.separator = ".";
        n.suffix.clear();
        assert_eq!(
            s.numbered_file(Path::new("renders/clip_o0.exr"), &n, 12),
            PathBuf::from("renders/clip_o0.0012.exr")
        );
    }

    #[test]
    fn output_track_normalize_defaults_true_and_round_trips_false() {
        let on: OutputTrack = serde_json::from_str(r#"{"bus":"B1"}"#).unwrap();
        assert!(on.normalize);
        assert_eq!(serde_json::to_string(&on).unwrap(), r#"{"bus":"B1"}"#);

        let off: OutputTrack = serde_json::from_str(r#"{"bus":"B2","normalize":false}"#).unwrap();
        assert!(!off.normalize);
        assert_eq!(
            serde_json::to_string(&off).unwrap(),
            r#"{"bus":"B2","normalize":false}"#
        );
    }

    #[test]
    fn estimated_size_bytes_handles_bitrate_pcm_and_empty_range() {
        let fps = crate::time::Rational::new(24, 1).unwrap();
        let mut v = VideoSettings::new(VideoCodec::H264, EncoderChoice::Auto);
        v.quality = Some(16);
        let mut s = ExportSettings {
            container: Container::Mov,
            video: Some(v),
            audio: Some(AudioSettings {
                codec: AudioCodec::Aac,
                bitrate: None,
                sample_rate: None,
                tracks: Vec::new(),
                loudness: None,
            }),
            declick: true,
            render_speed: None,
        };
        assert_eq!(
            estimated_size_bytes(&s, (1920, 1080), fps, 0, 48_000, &[2]),
            0
        );
        assert_eq!(format_file_size(0), "0.00 MB");

        let v = s.video.as_mut().unwrap();
        v.quality = None;
        v.bitrate = Some(8_000_000);
        s.audio = Some(AudioSettings {
            codec: AudioCodec::Aac,
            bitrate: Some(256_000),
            sample_rate: Some(48_000),
            tracks: Vec::new(),
            loudness: None,
        });
        let ten_secs = estimated_size_bytes(&s, (1920, 1080), fps, 240, 48_000, &[2]);
        assert_eq!(ten_secs, 10_375_696);
        assert_eq!(format_file_size(ten_secs), "9.90 MB");
        assert_eq!(format_file_size(2 * 1024 * 1024 * 1024), "2.00 GB");

        let wav = ExportSettings {
            container: Container::Wav,
            video: None,
            audio: Some(AudioSettings {
                codec: AudioCodec::PcmS24,
                bitrate: None,
                sample_rate: None,
                tracks: Vec::new(),
                loudness: None,
            }),
            declick: true,
            render_speed: None,
        };
        let wav_ten = estimated_size_bytes(&wav, (1920, 1080), fps, 240, 48_000, &[2]);
        assert_eq!(wav_ten, 2_898_496);
    }

    #[test]
    fn more_output_data_burn_in_defaults_and_round_trips() {
        let plain: MoreOutput =
            serde_json::from_str(r#"{"container":"mp4","codec":"h264"}"#).unwrap();
        assert_eq!(plain.data_burn_in, DataBurnIn::SameAsProject);
        assert!(
            !serde_json::to_string(&plain)
                .unwrap()
                .contains("data_burn_in")
        );
        let clean: MoreOutput =
            serde_json::from_str(r#"{"container":"mp4","codec":"h264","data_burn_in":"none"}"#)
                .unwrap();
        assert_eq!(clean.data_burn_in, DataBurnIn::None);
        assert!(
            serde_json::to_string(&clean)
                .unwrap()
                .contains(r#""data_burn_in":"none""#)
        );
    }

    #[test]
    fn estimated_audio_bytes_uses_codec_default_bitrates_for_aac_opus_and_mp3() {
        let fps = crate::time::Rational::new(24, 1).unwrap();
        let make = |container: Container, codec: AudioCodec| ExportSettings {
            container,
            video: None,
            audio: Some(AudioSettings {
                codec,
                bitrate: None,
                sample_rate: Some(48_000),
                tracks: Vec::new(),
                loudness: None,
            }),
            declick: false,
            render_speed: None,
        };
        assert_eq!(
            estimated_size_bytes(
                &make(Container::Ogg, AudioCodec::Opus),
                (1920, 1080),
                fps,
                240,
                48_000,
                &[2]
            ),
            205_096
        );
        assert_eq!(
            estimated_size_bytes(
                &make(Container::Mp3, AudioCodec::Mp3),
                (1920, 1080),
                fps,
                240,
                48_000,
                &[2]
            ),
            406_096
        );
        assert_eq!(
            estimated_size_bytes(
                &make(Container::M4a, AudioCodec::Aac),
                (1920, 1080),
                fps,
                240,
                48_000,
                &[2]
            ),
            406_096
        );
    }
}
