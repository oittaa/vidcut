use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::model::Hdr;

pub const EXPOSURE_RANGE: RangeInclusive<f64> = -5.0..=5.0;
pub const KELVIN_RANGE: RangeInclusive<f64> = 2000.0..=50_000.0;
pub const TINT_RANGE: RangeInclusive<f64> = -150.0..=150.0;
pub const DNG_SHARPNESS_RANGE: RangeInclusive<f64> = 0.0..=100.0;
pub const DNG_SLIDER_RANGE: RangeInclusive<f64> = -100.0..=100.0;
pub const DNG_DEFAULT_SHARPNESS: f64 = 20.0;
pub const DNG_DEFAULT_KELVIN: f64 = 6500.0;
pub const BRAW_DEFAULT_KELVIN: f64 = 5500.0;
pub const BRAW_SATURATION_RANGE: RangeInclusive<f64> = 0.0..=4.0;
pub const BRAW_CONTRAST_RANGE: RangeInclusive<f64> = 0.0..=2.0;
pub const BRAW_MIDPOINT_RANGE: RangeInclusive<f64> = 0.0..=1.0;
pub const BRAW_ROLLOFF_RANGE: RangeInclusive<f64> = 0.0..=2.0;
pub const BRAW_WHITE_LEVEL_RANGE: RangeInclusive<f64> = 0.0..=2.0;
pub const BRAW_BLACK_LEVEL_RANGE: RangeInclusive<f64> = -1.0..=1.0;
pub const BRAW_DEFAULT_MIDPOINT: f64 = 0.38;

/// The Camera Raw format of a media file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RawFormat {
    /// CinemaDNG still or image sequence (`.dng`).
    CinemaDng,
    /// Blackmagic RAW clip (`.braw`).
    BlackmagicRaw,
}

impl RawFormat {
    pub const ALL: [Self; 2] = [Self::CinemaDng, Self::BlackmagicRaw];

    pub fn title(self) -> &'static str {
        match self {
            Self::CinemaDng => "CinemaDNG",
            Self::BlackmagicRaw => "Blackmagic RAW",
        }
    }

    pub fn default_title(self) -> &'static str {
        match self {
            Self::CinemaDng => "CinemaDNG Default",
            Self::BlackmagicRaw => "Blackmagic RAW Default",
        }
    }
}

/// The debayer resolution of a Camera Raw decode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RawDecodeQuality {
    /// Full resolution.
    #[default]
    Full,
    /// Half resolution.
    Half,
    /// Quarter resolution.
    Quarter,
    /// Eighth resolution (Blackmagic RAW only).
    Eighth,
}

impl RawDecodeQuality {
    pub const DNG_ALL: [Self; 3] = [Self::Full, Self::Half, Self::Quarter];
    pub const BRAW_ALL: [Self; 4] = [Self::Full, Self::Half, Self::Quarter, Self::Eighth];

    pub fn is_full(&self) -> bool {
        *self == Self::Full
    }

    pub fn divisor(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Half => 2,
            Self::Quarter => 4,
            Self::Eighth => 8,
        }
    }

    pub fn for_format(self, format: RawFormat) -> Self {
        match (format, self) {
            (RawFormat::CinemaDng, Self::Eighth) => Self::Quarter,
            (_, q) => q,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Full => "Full Res.",
            Self::Half => "Half Res.",
            Self::Quarter => "Quarter Res.",
            Self::Eighth => "Eighth Res.",
        }
    }
}

/// Per-clip debayer resolution override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipDecodeQuality {
    /// Use the project's Decode Quality.
    #[default]
    Project,
    /// Full resolution.
    Full,
    /// Half resolution.
    Half,
    /// Quarter resolution.
    Quarter,
    /// Eighth resolution (Blackmagic RAW only).
    Eighth,
}

impl ClipDecodeQuality {
    pub const DNG_ALL: [Self; 4] = [Self::Project, Self::Full, Self::Half, Self::Quarter];
    pub const BRAW_ALL: [Self; 5] = [
        Self::Project,
        Self::Full,
        Self::Half,
        Self::Quarter,
        Self::Eighth,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn explicit(self) -> Option<RawDecodeQuality> {
        match self {
            Self::Project => None,
            Self::Full => Some(RawDecodeQuality::Full),
            Self::Half => Some(RawDecodeQuality::Half),
            Self::Quarter => Some(RawDecodeQuality::Quarter),
            Self::Eighth => Some(RawDecodeQuality::Eighth),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Use Project Setting",
            Self::Full => "Full Res.",
            Self::Half => "Half Res.",
            Self::Quarter => "Quarter Res.",
            Self::Eighth => "Eighth Res.",
        }
    }
}

/// Which settings a project uses to decode Camera Raw media of one format.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectDecodeUsing {
    /// Each clip's embedded or sidecar camera metadata.
    #[default]
    CameraMetadata,
    /// The project's Camera Raw settings.
    Project,
    /// The format's built-in defaults.
    FormatDefault,
}

impl ProjectDecodeUsing {
    pub const ALL: [Self; 3] = [Self::CameraMetadata, Self::Project, Self::FormatDefault];

    pub fn is_camera_metadata(&self) -> bool {
        *self == Self::CameraMetadata
    }

    pub fn title(self, format: RawFormat) -> &'static str {
        match self {
            Self::CameraMetadata => "Camera Metadata",
            Self::Project => "Project",
            Self::FormatDefault => format.default_title(),
        }
    }
}

/// Which settings a clip uses to decode its Camera Raw picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipDecodeUsing {
    /// Follow the project's Camera Raw settings.
    #[default]
    Project,
    /// Use this clip's embedded or sidecar camera metadata.
    CameraMetadata,
    /// Use this clip's own Camera Raw settings.
    Clip,
    /// Use the format's built-in defaults.
    FormatDefault,
}

impl ClipDecodeUsing {
    pub const ALL: [Self; 4] = [
        Self::Project,
        Self::CameraMetadata,
        Self::Clip,
        Self::FormatDefault,
    ];

    pub fn is_project(&self) -> bool {
        *self == Self::Project
    }

    pub fn title(self, format: RawFormat) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::CameraMetadata => "Camera Metadata",
            Self::Clip => "Clip",
            Self::FormatDefault => format.default_title(),
        }
    }
}

/// Color science generation for Camera Raw decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RawColorScience {
    /// Follow the clip's camera metadata.
    #[default]
    CameraMetadata,
    /// Generation 4 color science.
    Gen4,
    /// Generation 5 color science (Blackmagic RAW).
    Gen5,
}

impl RawColorScience {
    pub const DNG_ALL: [Self; 2] = [Self::CameraMetadata, Self::Gen4];
    pub const BRAW_ALL: [Self; 3] = [Self::CameraMetadata, Self::Gen4, Self::Gen5];

    pub fn is_camera_metadata(&self) -> bool {
        *self == Self::CameraMetadata
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::CameraMetadata => "Camera Metadata",
            Self::Gen4 => "Gen 4",
            Self::Gen5 => "Gen 5",
        }
    }

    pub fn generation(self) -> Option<u16> {
        match self {
            Self::CameraMetadata => None,
            Self::Gen4 => Some(4),
            Self::Gen5 => Some(5),
        }
    }

    pub fn from_generation(generation: u16) -> Option<Self> {
        match generation {
            4 => Some(Self::Gen4),
            5 => Some(Self::Gen5),
            _ => None,
        }
    }
}

/// White balance preset for Camera Raw decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhiteBalancePreset {
    /// As Shot from the camera metadata.
    #[default]
    AsShot,
    /// Daylight preset.
    Daylight,
    /// Cloudy preset.
    Cloudy,
    /// Shade preset.
    Shade,
    /// Tungsten preset.
    Tungsten,
    /// Fluorescent preset.
    Fluorescent,
    /// Flash preset.
    Flash,
    /// Custom Color Temp and Tint values.
    Custom,
}

impl WhiteBalancePreset {
    pub const ALL: [Self; 8] = [
        Self::AsShot,
        Self::Daylight,
        Self::Cloudy,
        Self::Shade,
        Self::Tungsten,
        Self::Fluorescent,
        Self::Flash,
        Self::Custom,
    ];

    pub fn is_as_shot(&self) -> bool {
        *self == Self::AsShot
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::AsShot => "As Shot",
            Self::Daylight => "Daylight",
            Self::Cloudy => "Cloudy",
            Self::Shade => "Shade",
            Self::Tungsten => "Tungsten",
            Self::Fluorescent => "Fluorescent",
            Self::Flash => "Flash",
            Self::Custom => "Custom",
        }
    }

    pub fn kelvin_tint(self, format: RawFormat) -> Option<(f64, f64)> {
        match (self, format) {
            (Self::AsShot | Self::Custom, _) => None,
            (Self::Daylight, RawFormat::CinemaDng) => Some((5500.0, 10.0)),
            (Self::Daylight, RawFormat::BlackmagicRaw) => Some((5600.0, 10.0)),
            (Self::Cloudy, _) => Some((6500.0, 10.0)),
            (Self::Shade, _) => Some((7500.0, 10.0)),
            (Self::Tungsten, RawFormat::CinemaDng) => Some((2850.0, 0.0)),
            (Self::Tungsten, RawFormat::BlackmagicRaw) => Some((3200.0, 0.0)),
            (Self::Fluorescent, RawFormat::CinemaDng) => Some((3800.0, 21.0)),
            (Self::Fluorescent, RawFormat::BlackmagicRaw) => Some((4000.0, 15.0)),
            (Self::Flash, _) => Some((5500.0, 0.0)),
        }
    }
}

/// Output color space for CinemaDNG decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DngColorSpace {
    /// Rec. 709 primaries.
    #[default]
    Rec709,
    /// P3 D60 primaries.
    P3D60,
    /// Blackmagic Design wide gamut primaries.
    BlackmagicDesign,
}

impl DngColorSpace {
    pub const ALL: [Self; 3] = [Self::Rec709, Self::P3D60, Self::BlackmagicDesign];

    pub fn is_rec709(&self) -> bool {
        *self == Self::Rec709
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Rec709 => "Rec. 709",
            Self::P3D60 => "P3 D60",
            Self::BlackmagicDesign => "Blackmagic Design",
        }
    }
}

/// Output gamma curve for CinemaDNG decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DngGamma {
    /// Rec. 709 transfer curve.
    #[default]
    Rec709,
    /// Pure power 2.4 gamma.
    #[serde(rename = "gamma_2_4")]
    Gamma24,
    /// Pure power 2.6 gamma.
    #[serde(rename = "gamma_2_6")]
    Gamma26,
    /// sRGB transfer curve.
    Srgb,
    /// Scene-linear output.
    Linear,
    /// Blackmagic Design Film log curve.
    BlackmagicDesignFilm,
    /// Blackmagic Design Video curve.
    BlackmagicDesignVideo,
}

impl DngGamma {
    pub const ALL: [Self; 7] = [
        Self::Rec709,
        Self::Gamma24,
        Self::Gamma26,
        Self::Srgb,
        Self::Linear,
        Self::BlackmagicDesignFilm,
        Self::BlackmagicDesignVideo,
    ];

    pub fn is_rec709(&self) -> bool {
        *self == Self::Rec709
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Rec709 => "Rec. 709",
            Self::Gamma24 => "2.4",
            Self::Gamma26 => "2.6",
            Self::Srgb => "sRGB",
            Self::Linear => "Linear",
            Self::BlackmagicDesignFilm => "Blackmagic Design Film",
            Self::BlackmagicDesignVideo => "Blackmagic Design Video",
        }
    }
}

/// Output color space for Blackmagic RAW decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrawColorSpace {
    /// Blackmagic Design Wide Gamut.
    #[default]
    BlackmagicDesign,
    /// Rec. 709 gamut.
    Rec709,
    /// Rec. 2020 gamut.
    Rec2020,
    /// DCI-P3 D65 gamut.
    DciP3D65,
    /// DCI-P3 Theater gamut.
    DciP3Theater,
    /// CIE 1931 XYZ D65.
    CieXyzD65,
    /// CIE 1931 XYZ D50 (PCS).
    CieXyzD50,
}

impl BrawColorSpace {
    pub const ALL: [Self; 7] = [
        Self::BlackmagicDesign,
        Self::Rec709,
        Self::Rec2020,
        Self::DciP3D65,
        Self::DciP3Theater,
        Self::CieXyzD65,
        Self::CieXyzD50,
    ];

    pub fn is_bmd(&self) -> bool {
        *self == Self::BlackmagicDesign
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::BlackmagicDesign => "Blackmagic Design",
            Self::Rec709 => "Rec. 709",
            Self::Rec2020 => "Rec. 2020",
            Self::DciP3D65 => "DCI-P3 D65",
            Self::DciP3Theater => "DCI-P3 Theater",
            Self::CieXyzD65 => "CIE 1931 XYZ D65",
            Self::CieXyzD50 => "CIE 1931 XYZ D50 (PCS)",
        }
    }

    pub fn sdk_name(self) -> &'static str {
        match self {
            Self::BlackmagicDesign => "Blackmagic Design",
            Self::Rec709 => "Rec.709",
            Self::Rec2020 => "Rec.2020",
            Self::DciP3D65 => "P3 D65",
            Self::DciP3Theater => "P3-DCI",
            Self::CieXyzD65 => "CIE 1931 XYZ D65",
            Self::CieXyzD50 => "CIE 1931 XYZ D50 (PCS)",
        }
    }

    pub fn from_sdk_name(name: &str) -> Option<Self> {
        match name.trim() {
            "Blackmagic Design" => Some(Self::BlackmagicDesign),
            "Rec.709" | "Rec. 709" => Some(Self::Rec709),
            "Rec.2020" | "Rec. 2020" => Some(Self::Rec2020),
            "P3 D65" | "DCI-P3 D65" => Some(Self::DciP3D65),
            "P3-DCI" | "DCI-P3 Theater" => Some(Self::DciP3Theater),
            "CIE 1931 XYZ D65" => Some(Self::CieXyzD65),
            "CIE 1931 XYZ D50 (PCS)" => Some(Self::CieXyzD50),
            _ => None,
        }
    }
}

/// Output gamma curve for Blackmagic RAW decoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrawGamma {
    /// Blackmagic Design Film log curve.
    #[default]
    BlackmagicDesignFilm,
    /// Blackmagic Design Video curve.
    BlackmagicDesignVideo,
    /// Blackmagic Design Extended Video curve.
    BlackmagicDesignExtendedVideo,
    /// Blackmagic Design Custom tone curve.
    BlackmagicDesignCustom,
    /// Scene-linear output.
    Linear,
    /// Rec. 2100 Hybrid Log-Gamma (HLG).
    Rec2100Hlg,
    /// Rec. 2100 ST2084 (PQ).
    Rec2100Pq,
}

impl BrawGamma {
    pub const ALL: [Self; 7] = [
        Self::BlackmagicDesignFilm,
        Self::BlackmagicDesignVideo,
        Self::BlackmagicDesignExtendedVideo,
        Self::BlackmagicDesignCustom,
        Self::Linear,
        Self::Rec2100Hlg,
        Self::Rec2100Pq,
    ];

    pub fn is_film(&self) -> bool {
        *self == Self::BlackmagicDesignFilm
    }

    pub fn is_custom(&self) -> bool {
        *self == Self::BlackmagicDesignCustom
    }

    pub fn hdr(self) -> Option<Hdr> {
        match self {
            Self::Rec2100Pq => Some(Hdr::Pq),
            Self::Rec2100Hlg => Some(Hdr::Hlg),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::BlackmagicDesignFilm => "Blackmagic Design Film",
            Self::BlackmagicDesignVideo => "Blackmagic Design Video",
            Self::BlackmagicDesignExtendedVideo => "Blackmagic Design Extended Video",
            Self::BlackmagicDesignCustom => "Blackmagic Design Custom",
            Self::Linear => "Linear",
            Self::Rec2100Hlg => "Rec. 2100 HLG",
            Self::Rec2100Pq => "Rec. 2100 ST2084 (PQ)",
        }
    }

    pub fn sdk_name(self) -> &'static str {
        match self {
            Self::BlackmagicDesignFilm => "Blackmagic Design Film",
            Self::BlackmagicDesignVideo => "Blackmagic Design Video",
            Self::BlackmagicDesignExtendedVideo => "Blackmagic Design Extended Video",
            Self::BlackmagicDesignCustom => "Blackmagic Design Custom",
            Self::Linear => "Linear",
            Self::Rec2100Hlg => "Rec.2100 Hybrid Log Gamma",
            Self::Rec2100Pq => "Rec.2100 ST2084 (PQ)",
        }
    }

    pub fn from_sdk_name(name: &str) -> Option<Self> {
        match name.trim() {
            "Blackmagic Design Film" => Some(Self::BlackmagicDesignFilm),
            "Blackmagic Design Video" => Some(Self::BlackmagicDesignVideo),
            "Blackmagic Design Extended Video" => Some(Self::BlackmagicDesignExtendedVideo),
            "Blackmagic Design Custom" => Some(Self::BlackmagicDesignCustom),
            "Linear" => Some(Self::Linear),
            "Rec.2100 Hybrid Log Gamma" | "Rec. 2100 Hybrid Log Gamma" => Some(Self::Rec2100Hlg),
            "Rec.2100 ST2084 (PQ)" | "Rec. 2100 ST2084 (PQ)" => Some(Self::Rec2100Pq),
            _ => None,
        }
    }
}

/// Which 3D LUT a Blackmagic RAW decode applies when `apply_lut` is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrawLutSource {
    /// The LUT referenced by the `.sidecar` file.
    #[default]
    Sidecar,
    /// The LUT embedded inside the `.braw` file.
    Embedded,
}

impl BrawLutSource {
    pub const ALL: [Self; 2] = [Self::Sidecar, Self::Embedded];

    pub fn is_sidecar(&self) -> bool {
        *self == Self::Sidecar
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Sidecar => "Sidecar",
            Self::Embedded => "Embedded",
        }
    }

    pub fn sdk_mode(self, apply: bool) -> &'static str {
        if !apply {
            return "Disabled";
        }
        match self {
            Self::Sidecar => "Sidecar",
            Self::Embedded => "Embedded",
        }
    }
}

macro_rules! development {
    (
        $(#[doc = $about:literal])+
        $format:ident $settings:ident,
        $(#[doc = $about_change:literal])+
        $change:ident {
            $(
                $(#[doc = $doc:literal])+
                #[serde($($serde:tt)+)]
                $field:ident: $ty:ty,
            )+
        }
    ) => {
        $(#[doc = $about])+
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(default, deny_unknown_fields)]
        pub struct $settings {
            $(
                $(#[doc = $doc])+
                #[serde($($serde)+)]
                pub $field: $ty,
            )+
        }

        $(#[doc = $about_change])+
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(default, deny_unknown_fields)]
        pub struct $change {
            $(
                $(#[doc = $doc])+
                #[serde(
                    deserialize_with = "crate::request::given",
                    skip_serializing_if = "Option::is_none"
                )]
                pub $field: Option<$ty>,
            )+
        }

        impl $settings {
            pub fn is_default(&self) -> bool {
                *self == Self::default()
            }

            pub fn edits_since(&self, was: &Self) -> Option<$change> {
                (self != was).then(|| $change {
                    $($field: (self.$field != was.$field).then(|| self.$field.clone()),)+
                })
            }

            fn whole(&self) -> $change {
                let custom = self.white_balance == WhiteBalancePreset::Custom;
                let whole = $change {
                    $($field: Some(self.$field.clone()),)+
                };
                $change {
                    color_temp: whole.color_temp.filter(|_| custom),
                    tint: whole.tint.filter(|_| custom),
                    ..whole
                }
            }

            pub fn balanced(mut self, as_shot: Option<(f64, f64)>) -> Self {
                let of_preset = match self.white_balance {
                    WhiteBalancePreset::AsShot => as_shot,
                    preset => preset.kelvin_tint(RawFormat::$format),
                };
                if let Some((color_temp, tint)) = of_preset {
                    (self.color_temp, self.tint) = (color_temp, tint);
                }
                self
            }

            pub fn change(&mut self, edits: &$change, as_shot: Option<(f64, f64)>) -> Result<()> {
                let own = edits.color_temp.is_some() || edits.tint.is_some();
                let kept = if own {
                    WhiteBalancePreset::Custom
                } else {
                    self.white_balance
                };
                let white_balance = edits.white_balance.unwrap_or(kept);
                if own && white_balance != WhiteBalancePreset::Custom {
                    return Err(Error::usage(
                        "color_temp and tint are the values of the white balance `custom`: leave out white_balance, or give `custom`",
                    ));
                }
                let mut now = self.clone().balanced(as_shot);
                $(if let Some(v) = &edits.$field {
                    now.$field = v.clone();
                })+
                now.white_balance = white_balance;
                if white_balance != WhiteBalancePreset::Custom {
                    let usual = Self::default();
                    (now.color_temp, now.tint) = (usual.color_temp, usual.tint);
                }
                now.validate()?;
                *self = now;
                Ok(())
            }
        }
    };
}

development! {
    /// CinemaDNG Camera Raw development parameters.
    CinemaDng CinemaDngSettings,
    /// A change to CinemaDNG development parameters: each value given replaces
    /// its own. The others stay.
    CinemaDngChange {
        /// Color science generation (`camera_metadata` or `gen4`).
        #[serde(skip_serializing_if = "RawColorScience::is_camera_metadata")]
        color_science: RawColorScience,
        /// White balance preset (`as_shot` by default). A change of `color_temp`
        /// or `tint` sets it to `custom`.
        #[serde(skip_serializing_if = "WhiteBalancePreset::is_as_shot")]
        white_balance: WhiteBalancePreset,
        /// Output color space (`rec709` by default).
        #[serde(skip_serializing_if = "DngColorSpace::is_rec709")]
        color_space: DngColorSpace,
        /// Output gamma curve (`rec709` by default).
        #[serde(skip_serializing_if = "DngGamma::is_rec709")]
        gamma: DngGamma,
        /// Reconstruct clipped highlights from unclipped color channels.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        highlight_recovery: bool,
        /// Apply the camera profile's tone curve before output gamma.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        apply_pre_tone_curve: bool,
        /// Apply soft highlight rolloff when `apply_pre_tone_curve` is off.
        #[serde(default = "is_true", skip_serializing_if = "is_on")]
        apply_soft_clip: bool,
        /// Sharpening strength, from 0 to 100. Default 20.
        #[serde(skip_serializing_if = "is_default_sharpness")]
        sharpness: f64,
        /// Highlight recovery/compression slider, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        highlights: f64,
        /// Shadow lift/crush slider, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        shadows: f64,
        /// Low-saturation vibrance boost, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        color_boost: f64,
        /// Overall color saturation, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        saturation: f64,
        /// Local midtone contrast, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        midtone_detail: f64,
        /// Black level lift, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        lift: f64,
        /// Highlight gain, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        gain: f64,
        /// S-curve contrast around 50%, from -100 to 100. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        contrast: f64,
        /// Exposure offset in stops, from -5 to 5. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        exposure: f64,
        /// Correlated color temperature in Kelvin, from 2000 to 50000. Default 6500.
        /// Only for the white balance `custom`: a preset has its own.
        #[serde(skip_serializing_if = "is_default_dng_kelvin")]
        color_temp: f64,
        /// Green-magenta white balance tint, from -150 to 150. Default 0.
        /// Only for the white balance `custom`: a preset has its own.
        #[serde(skip_serializing_if = "is_zero")]
        tint: f64,
    }
}

impl Default for CinemaDngSettings {
    fn default() -> Self {
        Self {
            color_science: RawColorScience::CameraMetadata,
            white_balance: WhiteBalancePreset::AsShot,
            color_space: DngColorSpace::Rec709,
            gamma: DngGamma::Rec709,
            highlight_recovery: false,
            apply_pre_tone_curve: false,
            apply_soft_clip: true,
            sharpness: DNG_DEFAULT_SHARPNESS,
            highlights: 0.0,
            shadows: 0.0,
            color_boost: 0.0,
            saturation: 0.0,
            midtone_detail: 0.0,
            lift: 0.0,
            gain: 0.0,
            contrast: 0.0,
            exposure: 0.0,
            color_temp: DNG_DEFAULT_KELVIN,
            tint: 0.0,
        }
    }
}

impl CinemaDngSettings {
    pub fn validate(&self) -> Result<()> {
        if self.color_science == RawColorScience::Gen5 {
            return Err(Error::usage(
                "CinemaDNG does not support Gen 5 color science",
            ));
        }
        check_range("sharpness", self.sharpness, DNG_SHARPNESS_RANGE)?;
        check_range("highlights", self.highlights, DNG_SLIDER_RANGE)?;
        check_range("shadows", self.shadows, DNG_SLIDER_RANGE)?;
        check_range("color_boost", self.color_boost, DNG_SLIDER_RANGE)?;
        check_range("saturation", self.saturation, DNG_SLIDER_RANGE)?;
        check_range("midtone_detail", self.midtone_detail, DNG_SLIDER_RANGE)?;
        check_range("lift", self.lift, DNG_SLIDER_RANGE)?;
        check_range("gain", self.gain, DNG_SLIDER_RANGE)?;
        check_range("contrast", self.contrast, DNG_SLIDER_RANGE)?;
        check_range("exposure", self.exposure, EXPOSURE_RANGE)?;
        check_range("color_temp", self.color_temp, KELVIN_RANGE)?;
        check_range("tint", self.tint, TINT_RANGE)?;
        Ok(())
    }
}

development! {
    /// Blackmagic RAW Camera Raw development parameters.
    BlackmagicRaw BrawSettings,
    /// A change to Blackmagic RAW development parameters: each value given
    /// replaces its own. The others stay.
    BrawChange {
        /// Color science generation (`camera_metadata`, `gen4` or `gen5`).
        #[serde(skip_serializing_if = "RawColorScience::is_camera_metadata")]
        color_science: RawColorScience,
        /// White balance preset (`as_shot` by default). A change of `color_temp`
        /// or `tint` sets it to `custom`.
        #[serde(skip_serializing_if = "WhiteBalancePreset::is_as_shot")]
        white_balance: WhiteBalancePreset,
        /// Output color space (`blackmagic_design` by default).
        #[serde(skip_serializing_if = "BrawColorSpace::is_bmd")]
        color_space: BrawColorSpace,
        /// Output gamma curve (`blackmagic_design_film` by default).
        #[serde(skip_serializing_if = "BrawGamma::is_film")]
        gamma: BrawGamma,
        /// ISO override; omitted uses camera metadata.
        #[serde(skip_serializing_if = "Option::is_none")]
        iso: Option<u32>,
        /// Exposure offset in stops, from -5 to 5. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        exposure: f64,
        /// Correlated color temperature in Kelvin, from 2000 to 50000. Default 5500.
        /// Only for the white balance `custom`: a preset has its own.
        #[serde(skip_serializing_if = "is_default_braw_kelvin")]
        color_temp: f64,
        /// Green-magenta white balance tint, from -150 to 150. Default 0.
        /// Only for the white balance `custom`: a preset has its own.
        #[serde(skip_serializing_if = "is_zero")]
        tint: f64,
        /// Reconstruct clipped highlights from unclipped color channels.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        highlight_recovery: bool,
        /// Enable Gen 5 gamut compression.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        gamut_compression: bool,
        /// Apply the sidecar or embedded 3D LUT.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        apply_lut: bool,
        /// Which 3D LUT to apply when `apply_lut` is on.
        #[serde(skip_serializing_if = "BrawLutSource::is_sidecar")]
        lut_source: BrawLutSource,
        /// Custom gamma saturation, from 0 to 4. Default 1.
        #[serde(skip_serializing_if = "is_one")]
        saturation: f64,
        /// Custom gamma contrast, from 0 to 2. Default 1.
        #[serde(skip_serializing_if = "is_one")]
        contrast: f64,
        /// Custom gamma midpoint, from 0 to 1. Default 0.38.
        #[serde(skip_serializing_if = "is_default_midpoint")]
        midpoint: f64,
        /// Custom gamma highlight rolloff, from 0 to 2. Default 1.
        #[serde(skip_serializing_if = "is_one")]
        highlight_rolloff: f64,
        /// Custom gamma shadow rolloff, from 0 to 2. Default 1.
        #[serde(skip_serializing_if = "is_one")]
        shadow_rolloff: f64,
        /// Custom gamma white level, from 0 to 2. Default 1.
        #[serde(skip_serializing_if = "is_one")]
        white_level: f64,
        /// Custom gamma black level, from -1 to 1. Default 0.
        #[serde(skip_serializing_if = "is_zero")]
        black_level: f64,
        /// Custom gamma Use Video Black Level flag.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        use_video_black_level: bool,
    }
}

impl Default for BrawSettings {
    fn default() -> Self {
        Self {
            color_science: RawColorScience::CameraMetadata,
            white_balance: WhiteBalancePreset::AsShot,
            color_space: BrawColorSpace::BlackmagicDesign,
            gamma: BrawGamma::BlackmagicDesignFilm,
            iso: None,
            exposure: 0.0,
            color_temp: BRAW_DEFAULT_KELVIN,
            tint: 0.0,
            highlight_recovery: false,
            gamut_compression: false,
            apply_lut: false,
            lut_source: BrawLutSource::Sidecar,
            saturation: 1.0,
            contrast: 1.0,
            midpoint: BRAW_DEFAULT_MIDPOINT,
            highlight_rolloff: 1.0,
            shadow_rolloff: 1.0,
            white_level: 1.0,
            black_level: 0.0,
            use_video_black_level: false,
        }
    }
}

impl BrawSettings {
    pub fn validate(&self) -> Result<()> {
        if let Some(iso) = self.iso
            && iso == 0
        {
            return Err(Error::usage("iso must be greater than zero"));
        }
        check_range("exposure", self.exposure, EXPOSURE_RANGE)?;
        check_range("color_temp", self.color_temp, KELVIN_RANGE)?;
        check_range("tint", self.tint, TINT_RANGE)?;
        check_range("saturation", self.saturation, BRAW_SATURATION_RANGE)?;
        check_range("contrast", self.contrast, BRAW_CONTRAST_RANGE)?;
        check_range("midpoint", self.midpoint, BRAW_MIDPOINT_RANGE)?;
        check_range(
            "highlight_rolloff",
            self.highlight_rolloff,
            BRAW_ROLLOFF_RANGE,
        )?;
        check_range("shadow_rolloff", self.shadow_rolloff, BRAW_ROLLOFF_RANGE)?;
        check_range("white_level", self.white_level, BRAW_WHITE_LEVEL_RANGE)?;
        check_range("black_level", self.black_level, BRAW_BLACK_LEVEL_RANGE)?;
        Ok(())
    }
}

/// Project-level CinemaDNG Camera Raw settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectCinemaDng {
    /// Debayer resolution for CinemaDNG clips that follow the project.
    #[serde(skip_serializing_if = "RawDecodeQuality::is_full")]
    pub decode_quality: RawDecodeQuality,
    /// Which settings CinemaDNG clips follow by default.
    #[serde(skip_serializing_if = "ProjectDecodeUsing::is_camera_metadata")]
    pub decode_using: ProjectDecodeUsing,
    /// Project CinemaDNG development settings (used when `decode_using` is `project`).
    #[serde(skip_serializing_if = "CinemaDngSettings::is_default")]
    pub settings: CinemaDngSettings,
    /// Keep each clip's metadata Exposure while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exposure_from_metadata: bool,
    /// Keep each clip's metadata Color Temp while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub color_temp_from_metadata: bool,
    /// Keep each clip's metadata Tint while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tint_from_metadata: bool,
}

impl ProjectCinemaDng {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<()> {
        if self.decode_quality == RawDecodeQuality::Eighth {
            return Err(Error::usage("CinemaDNG does not support eighth resolution"));
        }
        self.settings.validate()
    }
}

/// Project-level Blackmagic RAW Camera Raw settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectBraw {
    /// Debayer resolution for Blackmagic RAW clips that follow the project.
    #[serde(skip_serializing_if = "RawDecodeQuality::is_full")]
    pub decode_quality: RawDecodeQuality,
    /// Which settings Blackmagic RAW clips follow by default.
    #[serde(skip_serializing_if = "ProjectDecodeUsing::is_camera_metadata")]
    pub decode_using: ProjectDecodeUsing,
    /// Project Blackmagic RAW development settings (used when `decode_using` is `project`).
    #[serde(skip_serializing_if = "BrawSettings::is_default")]
    pub settings: BrawSettings,
    /// Keep each clip's metadata Exposure while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exposure_from_metadata: bool,
    /// Keep each clip's metadata Color Temp while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub color_temp_from_metadata: bool,
    /// Keep each clip's metadata Tint while `decode_using` is `project`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tint_from_metadata: bool,
}

impl ProjectBraw {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<()> {
        self.settings.validate()
    }
}

/// A change to the project's Camera Raw settings of one format: each value
/// given replaces its own. The others stay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectRawChange<S> {
    /// Debayer resolution for the clips that follow the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_quality: Option<RawDecodeQuality>,
    /// Which settings the clips follow by default. Left out, a given
    /// `settings` sets it to `project`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_using: Option<ProjectDecodeUsing>,
    /// Project development settings (used when `decode_using` is `project`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<S>,
    /// Keep each clip's metadata Exposure while `decode_using` is `project`.
    /// Left out, a given exposure turns it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_from_metadata: Option<bool>,
    /// Keep each clip's metadata Color Temp while `decode_using` is `project`.
    /// Left out, a given color temperature or a preset turns it off. A given
    /// tint turns it on when the white balance was `as_shot`, so each clip keeps
    /// its own color temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_temp_from_metadata: Option<bool>,
    /// Keep each clip's metadata Tint while `decode_using` is `project`.
    /// Left out, a given tint or a preset turns it off. A given color
    /// temperature turns it on when the white balance was `as_shot`, so each
    /// clip keeps its own tint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint_from_metadata: Option<bool>,
}

macro_rules! project_development {
    ($project:ident, $change:ident) => {
        impl $project {
            pub fn whole(&self) -> ProjectRawChange<$change> {
                ProjectRawChange {
                    decode_quality: Some(self.decode_quality),
                    decode_using: Some(self.decode_using),
                    settings: Some(self.settings.whole()),
                    exposure_from_metadata: Some(self.exposure_from_metadata),
                    color_temp_from_metadata: Some(self.color_temp_from_metadata),
                    tint_from_metadata: Some(self.tint_from_metadata),
                }
            }

            pub fn change(&mut self, edits: &ProjectRawChange<$change>) -> Result<()> {
                if let Some(quality) = edits.decode_quality {
                    self.decode_quality = quality;
                }
                if let Some(set) = &edits.settings {
                    let as_shot = self.settings.white_balance == WhiteBalancePreset::AsShot;
                    self.settings.change(set, None)?;
                    self.decode_using = ProjectDecodeUsing::Project;
                    let (temp, tint) = (set.color_temp.is_some(), set.tint.is_some());
                    let preset =
                        (set.white_balance).is_some_and(|w| w != WhiteBalancePreset::Custom);
                    let follows = |now: bool, own: bool, other: bool| {
                        !own && !preset && (now || (as_shot && other))
                    };
                    self.exposure_from_metadata &= set.exposure.is_none();
                    self.color_temp_from_metadata =
                        follows(self.color_temp_from_metadata, temp, tint);
                    self.tint_from_metadata = follows(self.tint_from_metadata, tint, temp);
                }
                for (now, edit) in [
                    (
                        &mut self.exposure_from_metadata,
                        edits.exposure_from_metadata,
                    ),
                    (
                        &mut self.color_temp_from_metadata,
                        edits.color_temp_from_metadata,
                    ),
                    (&mut self.tint_from_metadata, edits.tint_from_metadata),
                ] {
                    *now = edit.unwrap_or(*now);
                }
                if let Some(using) = edits.decode_using {
                    self.decode_using = using;
                }
                self.validate()
            }
        }
    };
}

project_development!(ProjectCinemaDng, CinemaDngChange);
project_development!(ProjectBraw, BrawChange);

/// Project-level Camera Raw settings for every supported RAW profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectCameraRaw {
    /// Project settings for CinemaDNG media.
    #[serde(skip_serializing_if = "ProjectCinemaDng::is_default")]
    pub cinema_dng: ProjectCinemaDng,
    /// Project settings for Blackmagic RAW media.
    #[serde(skip_serializing_if = "ProjectBraw::is_default")]
    pub blackmagic_raw: ProjectBraw,
}

impl ProjectCameraRaw {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn whole(&self) -> ProjectCameraRawChange {
        ProjectCameraRawChange {
            cinema_dng: Some(self.cinema_dng.whole()),
            blackmagic_raw: Some(self.blackmagic_raw.whole()),
        }
    }

    pub fn change(&mut self, edits: &ProjectCameraRawChange) -> Result<()> {
        if let Some(edits) = &edits.cinema_dng {
            self.cinema_dng.change(edits)?;
        }
        if let Some(edits) = &edits.blackmagic_raw {
            self.blackmagic_raw.change(edits)?;
        }
        Ok(())
    }
}

/// A change to the project's Camera Raw settings: each value given replaces
/// its own. The others stay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectCameraRawChange {
    /// Project settings for CinemaDNG media.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cinema_dng: Option<ProjectRawChange<CinemaDngChange>>,
    /// Project settings for Blackmagic RAW media.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackmagic_raw: Option<ProjectRawChange<BrawChange>>,
}

/// Camera Raw metadata discovered when probing a RAW media item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RawInfo {
    /// Detected Camera Raw format.
    pub format: RawFormat,
    /// Camera model name from file metadata, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Default color science from camera metadata, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_science: Option<RawColorScience>,
    /// Default color space name from camera metadata, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
    /// Default gamma name from camera metadata, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<String>,
    /// Camera metadata ISO, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<u32>,
    /// Valid ISO steps reported by the camera or SDK.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iso_list: Vec<u32>,
    /// Baseline or camera metadata exposure in stops.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub exposure: f64,
    /// As-shot correlated color temperature in Kelvin.
    pub color_temp: f64,
    /// As-shot green-magenta tint.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tint: f64,
    /// True when a `.sidecar` file was found beside the clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sidecar: bool,
    /// Camera metadata CinemaDNG defaults, when `format` is `cinema_dng`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dng_default: Option<CinemaDngSettings>,
    /// Camera metadata (and sidecar) Blackmagic RAW defaults, when `format` is `blackmagic_raw`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub braw_default: Option<BrawSettings>,
}

impl RawInfo {
    fn as_shot(&self) -> (f64, f64) {
        (
            self.color_temp
                .clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end()),
            self.tint.clamp(*TINT_RANGE.start(), *TINT_RANGE.end()),
        )
    }

    fn metadata_exposure(&self) -> f64 {
        self.exposure
            .clamp(*EXPOSURE_RANGE.start(), *EXPOSURE_RANGE.end())
    }

    pub fn default_dng(&self) -> CinemaDngSettings {
        let (color_temp, tint) = self.as_shot();
        CinemaDngSettings {
            exposure: self.metadata_exposure(),
            color_temp,
            tint,
            ..self.dng_default.clone().unwrap_or_default()
        }
    }

    pub fn default_braw(&self) -> BrawSettings {
        let (color_temp, tint) = self.as_shot();
        let s = self.braw_default.clone().unwrap_or_default();
        BrawSettings {
            iso: s.iso.or(self.iso),
            exposure: self.metadata_exposure(),
            color_temp,
            tint,
            ..s
        }
    }
}

/// Per-clip Camera Raw settings stored on a timeline clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ClipCameraRaw {
    /// Per-clip debayer resolution override.
    #[serde(skip_serializing_if = "ClipDecodeQuality::is_project")]
    pub decode_quality: ClipDecodeQuality,
    /// Which settings this clip decodes with.
    #[serde(skip_serializing_if = "ClipDecodeUsing::is_project")]
    pub decode_using: ClipDecodeUsing,
    /// Clip-level CinemaDNG settings (used when `decode_using` is `clip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cinema_dng: Option<CinemaDngSettings>,
    /// Clip-level Blackmagic RAW settings (used when `decode_using` is `clip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackmagic_raw: Option<BrawSettings>,
}

impl ClipCameraRaw {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self, format: RawFormat) -> Result<()> {
        if format == RawFormat::CinemaDng && self.decode_quality == ClipDecodeQuality::Eighth {
            return Err(Error::usage("CinemaDNG does not support eighth resolution"));
        }
        match format {
            RawFormat::CinemaDng => {
                if self.blackmagic_raw.is_some() {
                    return Err(Self::other_format(format));
                }
                if let Some(s) = &self.cinema_dng {
                    s.validate()?;
                }
            }
            RawFormat::BlackmagicRaw => {
                if self.cinema_dng.is_some() {
                    return Err(Self::other_format(format));
                }
                if let Some(s) = &self.blackmagic_raw {
                    s.validate()?;
                }
            }
        }
        Ok(())
    }
}

/// A change to the Camera Raw settings of a clip: each value given replaces
/// its own. The others stay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ClipRawChange {
    /// Per-clip debayer resolution override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_quality: Option<ClipDecodeQuality>,
    /// Which settings this clip decodes with. `clip` starts from the values
    /// that the clip shows now. Left out, a given `cinema_dng` or
    /// `blackmagic_raw` sets it to `clip`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_using: Option<ClipDecodeUsing>,
    /// Clip-level CinemaDNG settings (used when `decode_using` is `clip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cinema_dng: Option<CinemaDngChange>,
    /// Clip-level Blackmagic RAW settings (used when `decode_using` is `clip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackmagic_raw: Option<BrawChange>,
}

impl ClipCameraRaw {
    pub fn change(
        &mut self,
        edits: &ClipRawChange,
        project: &ProjectCameraRaw,
        info: &RawInfo,
    ) -> Result<()> {
        let shown = ResolvedCameraRaw::resolve(project, Some(self), info, false).params;
        let as_shot = Some(info.as_shot());
        if let Some(quality) = edits.decode_quality {
            self.decode_quality = quality;
        }
        if edits.cinema_dng.is_some() || edits.blackmagic_raw.is_some() {
            self.decode_using = ClipDecodeUsing::Clip;
        }
        if let Some(using) = edits.decode_using {
            self.decode_using = using;
        }
        let own = self.decode_using == ClipDecodeUsing::Clip;
        match shown {
            ResolvedRawParams::CinemaDng(shown) => {
                if edits.blackmagic_raw.is_some() {
                    return Err(Self::other_format(info.format));
                }
                if own || edits.cinema_dng.is_some() {
                    let edits = edits.cinema_dng.clone().unwrap_or_default();
                    self.cinema_dng
                        .get_or_insert(shown)
                        .change(&edits, as_shot)?;
                }
            }
            ResolvedRawParams::BlackmagicRaw(shown) => {
                if edits.cinema_dng.is_some() {
                    return Err(Self::other_format(info.format));
                }
                if own || edits.blackmagic_raw.is_some() {
                    let edits = edits.blackmagic_raw.clone().unwrap_or_default();
                    self.blackmagic_raw
                        .get_or_insert(shown)
                        .change(&edits, as_shot)?;
                }
            }
        }
        self.validate(info.format)
    }

    fn other_format(format: RawFormat) -> Error {
        Error::usage(match format {
            RawFormat::CinemaDng => "blackmagic_raw settings cannot be set on a CinemaDNG clip",
            RawFormat::BlackmagicRaw => {
                "cinema_dng settings cannot be set on a Blackmagic RAW clip"
            }
        })
    }
}

/// Effective Camera Raw parameters resolved for one render or playback piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResolvedCameraRaw {
    /// Debayer resolution to decode at.
    pub decode_quality: RawDecodeQuality,
    /// Format-specific effective development parameters.
    pub params: ResolvedRawParams,
}

/// Format-specific effective Camera Raw parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum ResolvedRawParams {
    CinemaDng(CinemaDngSettings),
    BlackmagicRaw(BrawSettings),
}

impl ResolvedCameraRaw {
    pub fn resolve(
        project: &ProjectCameraRaw,
        clip: Option<&ClipCameraRaw>,
        info: &RawInfo,
        force_highest_quality: bool,
    ) -> Self {
        let clip_quality = clip.map(|c| c.decode_quality).unwrap_or_default();
        let clip_using = clip.map(|c| c.decode_using).unwrap_or_default();
        let project_quality = match info.format {
            RawFormat::CinemaDng => project.cinema_dng.decode_quality,
            RawFormat::BlackmagicRaw => project.blackmagic_raw.decode_quality,
        };
        let decode_quality = if force_highest_quality {
            RawDecodeQuality::Full
        } else {
            clip_quality
                .explicit()
                .unwrap_or(project_quality)
                .for_format(info.format)
        };
        let params = match info.format {
            RawFormat::CinemaDng => {
                let s = resolve_dng(&project.cinema_dng, clip, clip_using, info);
                ResolvedRawParams::CinemaDng(s)
            }
            RawFormat::BlackmagicRaw => {
                let s = resolve_braw(&project.blackmagic_raw, clip, clip_using, info);
                ResolvedRawParams::BlackmagicRaw(s)
            }
        };
        Self {
            decode_quality,
            params,
        }
    }

    pub fn format(&self) -> RawFormat {
        match &self.params {
            ResolvedRawParams::CinemaDng(_) => RawFormat::CinemaDng,
            ResolvedRawParams::BlackmagicRaw(_) => RawFormat::BlackmagicRaw,
        }
    }

    pub fn hdr(&self) -> Option<Hdr> {
        match &self.params {
            ResolvedRawParams::CinemaDng(_) => None,
            ResolvedRawParams::BlackmagicRaw(s) => s.gamma.hdr(),
        }
    }
}

macro_rules! with_metadata {
    ($project:expr, $info:expr) => {{
        let (project, info) = ($project, $info);
        let (color_temp, tint) = info.as_shot();
        let mut s = project.settings.clone().balanced(Some((color_temp, tint)));
        if project.exposure_from_metadata {
            s.exposure = info.metadata_exposure();
        }
        if project.color_temp_from_metadata {
            s.color_temp = color_temp;
        }
        if project.tint_from_metadata {
            s.tint = tint;
        }
        if (project.color_temp_from_metadata || project.tint_from_metadata)
            && s.white_balance != WhiteBalancePreset::AsShot
        {
            s.white_balance = WhiteBalancePreset::Custom;
        }
        s
    }};
}

fn resolve_dng(
    proj: &ProjectCinemaDng,
    clip: Option<&ClipCameraRaw>,
    clip_using: ClipDecodeUsing,
    info: &RawInfo,
) -> CinemaDngSettings {
    let s = match clip_using {
        ClipDecodeUsing::CameraMetadata => info.default_dng(),
        ClipDecodeUsing::FormatDefault => CinemaDngSettings::default(),
        ClipDecodeUsing::Clip => clip
            .and_then(|c| c.cinema_dng.clone())
            .unwrap_or_else(|| info.default_dng()),
        ClipDecodeUsing::Project => match proj.decode_using {
            ProjectDecodeUsing::CameraMetadata => info.default_dng(),
            ProjectDecodeUsing::FormatDefault => CinemaDngSettings::default(),
            ProjectDecodeUsing::Project => with_metadata!(proj, info),
        },
    };
    s.balanced(Some(info.as_shot()))
}

fn resolve_braw(
    proj: &ProjectBraw,
    clip: Option<&ClipCameraRaw>,
    clip_using: ClipDecodeUsing,
    info: &RawInfo,
) -> BrawSettings {
    let mut s = match clip_using {
        ClipDecodeUsing::CameraMetadata => info.default_braw(),
        ClipDecodeUsing::FormatDefault => BrawSettings::default(),
        ClipDecodeUsing::Clip => clip
            .and_then(|c| c.blackmagic_raw.clone())
            .unwrap_or_else(|| info.default_braw()),
        ClipDecodeUsing::Project => match proj.decode_using {
            ProjectDecodeUsing::CameraMetadata => info.default_braw(),
            ProjectDecodeUsing::FormatDefault => BrawSettings::default(),
            ProjectDecodeUsing::Project => with_metadata!(proj, info),
        },
    };
    s.iso = s.iso.or(info.iso);
    s.balanced(Some(info.as_shot()))
}

pub fn sidecar_path(clip_path: &Path) -> PathBuf {
    clip_path.with_extension("sidecar")
}

pub fn parse_braw_sidecar(bytes: &[u8], base: &BrawSettings) -> Result<BrawSettings> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| Error::media(format!("sidecar JSON is not valid: {e}")))?;
    let Some(obj) = val.as_object() else {
        return Err(Error::media("sidecar JSON must be an object"));
    };
    let mut out = base.clone();
    if let Some(generation) = obj.get("colorScienceGen").and_then(Value::as_u64)
        && let Some(cs) = RawColorScience::from_generation(generation as u16)
    {
        out.color_science = cs;
    }
    if let Some(gamma) = obj.get("gamma").and_then(Value::as_str)
        && let Some(g) = BrawGamma::from_sdk_name(gamma)
    {
        out.gamma = g;
    }
    if let Some(gamut) = obj.get("gamut").and_then(Value::as_str)
        && let Some(cs) = BrawColorSpace::from_sdk_name(gamut)
    {
        out.color_space = cs;
    }
    if let Some(k) = obj.get("whiteBalanceKelvin").and_then(Value::as_f64) {
        out.color_temp = k.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
        out.white_balance = WhiteBalancePreset::Custom;
    }
    if let Some(t) = obj.get("whiteBalanceTint").and_then(Value::as_f64) {
        out.tint = t.clamp(*TINT_RANGE.start(), *TINT_RANGE.end());
        out.white_balance = WhiteBalancePreset::Custom;
    }
    if let Some(e) = obj.get("exposure").and_then(Value::as_f64) {
        out.exposure = e.clamp(*EXPOSURE_RANGE.start(), *EXPOSURE_RANGE.end());
    }
    if let Some(iso) = obj.get("iso").and_then(Value::as_u64)
        && iso > 0
    {
        out.iso = Some(iso as u32);
    }
    if let Some(v) = sidecar_bool(obj, "highlightRecovery") {
        out.highlight_recovery = v;
    }
    if let Some(v) = sidecar_bool(obj, "gamutCompressionEnable") {
        out.gamut_compression = v;
    }
    if let Some(mode) = obj.get("post3DLUTMode").and_then(Value::as_str) {
        match mode {
            "Disabled" => out.apply_lut = false,
            "Sidecar" => {
                out.apply_lut = true;
                out.lut_source = BrawLutSource::Sidecar;
            }
            "Embedded" => {
                out.apply_lut = true;
                out.lut_source = BrawLutSource::Embedded;
            }
            _ => {}
        }
    }
    if let Some(v) = obj.get("toneCurveSaturation").and_then(Value::as_f64) {
        out.saturation = v.clamp(*BRAW_SATURATION_RANGE.start(), *BRAW_SATURATION_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveContrast").and_then(Value::as_f64) {
        out.contrast = v.clamp(*BRAW_CONTRAST_RANGE.start(), *BRAW_CONTRAST_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveMidpoint").and_then(Value::as_f64) {
        out.midpoint = v.clamp(*BRAW_MIDPOINT_RANGE.start(), *BRAW_MIDPOINT_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveHighlights").and_then(Value::as_f64) {
        out.highlight_rolloff = v.clamp(*BRAW_ROLLOFF_RANGE.start(), *BRAW_ROLLOFF_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveShadows").and_then(Value::as_f64) {
        out.shadow_rolloff = v.clamp(*BRAW_ROLLOFF_RANGE.start(), *BRAW_ROLLOFF_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveWhiteLevel").and_then(Value::as_f64) {
        out.white_level = v.clamp(
            *BRAW_WHITE_LEVEL_RANGE.start(),
            *BRAW_WHITE_LEVEL_RANGE.end(),
        );
    }
    if let Some(v) = obj.get("toneCurveBlackLevel").and_then(Value::as_f64) {
        out.black_level = v.clamp(
            *BRAW_BLACK_LEVEL_RANGE.start(),
            *BRAW_BLACK_LEVEL_RANGE.end(),
        );
    }
    if let Some(v) = sidecar_bool(obj, "toneCurveVideoBlackLevel") {
        out.use_video_black_level = v;
    }
    Ok(out)
}

pub fn format_braw_sidecar(settings: &BrawSettings) -> Result<Vec<u8>> {
    settings.validate()?;
    let mut map = Map::new();
    if let Some(generation) = settings.color_science.generation() {
        map.insert("colorScienceGen".into(), Value::from(generation));
    }
    map.insert("gamma".into(), Value::from(settings.gamma.sdk_name()));
    map.insert("gamut".into(), Value::from(settings.color_space.sdk_name()));
    map.insert(
        "whiteBalanceKelvin".into(),
        Value::from(settings.color_temp.round() as u32),
    );
    map.insert(
        "whiteBalanceTint".into(),
        Value::from(settings.tint.round() as i32),
    );
    map.insert("exposure".into(), Value::from(settings.exposure));
    if let Some(iso) = settings.iso {
        map.insert("iso".into(), Value::from(iso));
    }
    map.insert(
        "highlightRecovery".into(),
        Value::from(u8::from(settings.highlight_recovery)),
    );
    map.insert(
        "gamutCompressionEnable".into(),
        Value::from(u8::from(settings.gamut_compression)),
    );
    map.insert(
        "post3DLUTMode".into(),
        Value::from(settings.lut_source.sdk_mode(settings.apply_lut)),
    );
    if settings.gamma.is_custom() {
        map.insert(
            "toneCurveSaturation".into(),
            Value::from(settings.saturation),
        );
        map.insert("toneCurveContrast".into(), Value::from(settings.contrast));
        map.insert("toneCurveMidpoint".into(), Value::from(settings.midpoint));
        map.insert(
            "toneCurveHighlights".into(),
            Value::from(settings.highlight_rolloff),
        );
        map.insert(
            "toneCurveShadows".into(),
            Value::from(settings.shadow_rolloff),
        );
        map.insert(
            "toneCurveWhiteLevel".into(),
            Value::from(settings.white_level),
        );
        map.insert(
            "toneCurveBlackLevel".into(),
            Value::from(settings.black_level),
        );
        map.insert(
            "toneCurveVideoBlackLevel".into(),
            Value::from(u8::from(settings.use_video_black_level)),
        );
    }
    serde_json::to_vec_pretty(&Value::Object(map))
        .map_err(|e| Error::media(format!("could not format sidecar JSON: {e}")))
}

fn sidecar_bool(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    let v = obj.get(key)?;
    if let Some(b) = v.as_bool() {
        return Some(b);
    }
    v.as_u64().map(|n| n != 0)
}

fn check_range(name: &str, value: f64, range: RangeInclusive<f64>) -> Result<()> {
    if !value.is_finite() || !range.contains(&value) {
        return Err(Error::usage(format!(
            "{name} must be between {} and {}",
            range.start(),
            range.end()
        )));
    }
    Ok(())
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_true() -> bool {
    true
}

fn is_on(v: &bool) -> bool {
    *v
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_default_sharpness(v: &f64) -> bool {
    *v == DNG_DEFAULT_SHARPNESS
}

fn is_default_dng_kelvin(v: &f64) -> bool {
    *v == DNG_DEFAULT_KELVIN
}

fn is_default_braw_kelvin(v: &f64) -> bool {
    *v == BRAW_DEFAULT_KELVIN
}

fn is_default_midpoint(v: &f64) -> bool {
    *v == BRAW_DEFAULT_MIDPOINT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dng_info() -> RawInfo {
        RawInfo {
            format: RawFormat::CinemaDng,
            camera: Some("TestCam".into()),
            color_science: Some(RawColorScience::Gen4),
            color_space: Some("Rec. 709".into()),
            gamma: Some("Rec. 709".into()),
            iso: Some(800),
            iso_list: Vec::new(),
            exposure: 0.5,
            color_temp: 5200.0,
            tint: 8.0,
            sidecar: false,
            dng_default: None,
            braw_default: None,
        }
    }

    #[test]
    fn resolves_project_metadata_overrides_and_export_full_res() {
        let mut proj = ProjectCameraRaw::default();
        proj.cinema_dng.decode_quality = RawDecodeQuality::Quarter;
        proj.cinema_dng.decode_using = ProjectDecodeUsing::Project;
        proj.cinema_dng.settings.exposure = 1.5;
        proj.cinema_dng.settings.white_balance = WhiteBalancePreset::Custom;
        proj.cinema_dng.settings.color_temp = 3200.0;
        proj.cinema_dng.settings.tint = -12.0;
        proj.cinema_dng.exposure_from_metadata = true;

        let info = sample_dng_info();
        let preview = ResolvedCameraRaw::resolve(&proj, None, &info, false);
        assert_eq!(preview.decode_quality, RawDecodeQuality::Quarter);
        let ResolvedRawParams::CinemaDng(s) = preview.params else {
            panic!("expected CinemaDng");
        };
        assert_eq!(s.exposure, 0.5);
        assert_eq!(s.color_temp, 3200.0);
        assert_eq!(s.tint, -12.0);

        let export = ResolvedCameraRaw::resolve(&proj, None, &info, true);
        assert_eq!(export.decode_quality, RawDecodeQuality::Full);
    }

    #[test]
    fn clip_override_supersedes_project_and_applies_wb_preset() {
        let proj = ProjectCameraRaw::default();
        let clip = ClipCameraRaw {
            decode_quality: ClipDecodeQuality::Half,
            decode_using: ClipDecodeUsing::Clip,
            cinema_dng: Some(CinemaDngSettings {
                white_balance: WhiteBalancePreset::Tungsten,
                exposure: -1.0,
                highlight_recovery: true,
                ..CinemaDngSettings::default()
            }),
            blackmagic_raw: None,
        };
        let resolved = ResolvedCameraRaw::resolve(&proj, Some(&clip), &sample_dng_info(), false);
        assert_eq!(resolved.decode_quality, RawDecodeQuality::Half);
        let ResolvedRawParams::CinemaDng(s) = resolved.params else {
            panic!("expected CinemaDng");
        };
        assert_eq!(s.color_temp, 2850.0);
        assert_eq!(s.tint, 0.0);
        assert_eq!(s.exposure, -1.0);
        assert!(s.highlight_recovery);
    }

    #[test]
    fn validation_rejects_out_of_range_and_wrong_format_fields() {
        let bad_dng = CinemaDngSettings {
            color_temp: 1500.0,
            ..CinemaDngSettings::default()
        };
        assert!(bad_dng.validate().is_err());

        let gen5_dng = CinemaDngSettings {
            color_science: RawColorScience::Gen5,
            ..CinemaDngSettings::default()
        };
        assert!(gen5_dng.validate().is_err());

        let eighth_dng = ClipCameraRaw {
            decode_quality: ClipDecodeQuality::Eighth,
            ..ClipCameraRaw::default()
        };
        assert!(eighth_dng.validate(RawFormat::CinemaDng).is_err());
        assert!(eighth_dng.validate(RawFormat::BlackmagicRaw).is_ok());
    }

    #[test]
    fn braw_sidecar_round_trips_custom_tone_curve_and_lut_mode() {
        let s = BrawSettings {
            color_science: RawColorScience::Gen5,
            white_balance: WhiteBalancePreset::Custom,
            color_space: BrawColorSpace::Rec2020,
            gamma: BrawGamma::BlackmagicDesignCustom,
            iso: Some(1600),
            exposure: 0.75,
            color_temp: 4800.0,
            tint: 14.0,
            highlight_recovery: true,
            gamut_compression: true,
            apply_lut: true,
            lut_source: BrawLutSource::Embedded,
            saturation: 1.25,
            contrast: 1.1,
            midpoint: 0.41,
            highlight_rolloff: 1.3,
            shadow_rolloff: 0.9,
            white_level: 1.05,
            black_level: -0.05,
            use_video_black_level: true,
        };
        let json = format_braw_sidecar(&s).unwrap();
        let parsed = parse_braw_sidecar(&json, &BrawSettings::default()).unwrap();
        assert_eq!(parsed, s);
        assert_eq!(
            sidecar_path(Path::new("/shoot/A001.braw")),
            PathBuf::from("/shoot/A001.sidecar")
        );
    }

    fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
        serde_json::json!({ "method": method, "params": params })
    }

    #[test]
    fn raw_set_reset_and_undo_update_render_plan_and_force_full_res() {
        use crate::test_support::{Fixture, media_info};

        let mut info = media_info(2.0, crate::time::Rational::new(24, 1).unwrap(), false);
        info.video.as_mut().unwrap().raw = Some(sample_dng_info());
        let mut f = Fixture::new(&[]);
        f.env = f.env.with("/shoot/A001.dng", info);
        f.ok(req(
            "media.add",
            serde_json::json!({ "paths": ["/shoot/A001.dng"] }),
        ));
        let clip = f.append("m1", 0, 24);

        f.ok(req(
            "raw.set",
            serde_json::json!({
                "clips": [clip],
                "decode_quality": "quarter",
                "decode_using": "clip",
                "cinema_dng": { "exposure": 1.25 }
            }),
        ));
        let got = f
            .ok(req("raw.get", serde_json::json!({ "clip": clip })))
            .result;
        assert_eq!(got["resolved"]["decode_quality"], "quarter");
        assert_eq!(got["resolved"]["params"]["exposure"], 1.25);

        let mut plan = crate::render::flatten(f.editor.project(), 0, 24).unwrap();
        let crate::render::VideoPiece::Source { camera_raw, .. } = &plan.video[0] else {
            panic!("expected Source");
        };
        assert_eq!(
            camera_raw.as_ref().unwrap().decode_quality,
            RawDecodeQuality::Quarter
        );
        plan.force_highest_raw_quality();
        let crate::render::VideoPiece::Source { camera_raw, .. } = &plan.video[0] else {
            panic!("expected Source");
        };
        assert_eq!(
            camera_raw.as_ref().unwrap().decode_quality,
            RawDecodeQuality::Full
        );

        f.ok(req("history.undo", serde_json::json!({})));
        let undone = f
            .ok(req("raw.get", serde_json::json!({ "clip": clip })))
            .result;
        assert_eq!(undone["resolved"]["decode_quality"], "full");
        assert_eq!(undone["resolved"]["params"]["exposure"], 0.5);
    }

    #[test]
    fn raw_sidecar_saves_and_reloads_braw_settings() {
        use crate::test_support::{Fixture, media_info};

        let dir = tempfile::tempdir().unwrap();
        let clip_path = dir.path().join("A001.braw");
        let mut info = media_info(2.0, crate::time::Rational::new(24, 1).unwrap(), false);
        info.video.as_mut().unwrap().raw = Some(RawInfo {
            format: RawFormat::BlackmagicRaw,
            camera: Some("Pocket 6K".into()),
            color_science: Some(RawColorScience::Gen5),
            color_space: Some("Blackmagic Design".into()),
            gamma: Some("Blackmagic Design Film".into()),
            iso: Some(800),
            iso_list: vec![400, 800, 1600],
            exposure: 0.0,
            color_temp: 5600.0,
            tint: 10.0,
            sidecar: false,
            dng_default: None,
            braw_default: None,
        });
        let mut f = Fixture::new(&[]);
        f.env = f.env.with(clip_path.to_str().unwrap(), info);
        f.ok(req(
            "media.add",
            serde_json::json!({ "paths": [clip_path] }),
        ));
        let clip = f.append("m1", 0, 24);

        f.ok(req(
            "raw.set",
            serde_json::json!({
                "clips": [clip],
                "decode_using": "clip",
                "blackmagic_raw": { "exposure": 1.5, "iso": 1600, "white_balance": "custom", "color_temp": 4400.0, "tint": -6.0 }
            }),
        ));
        f.ok(req(
            "raw.sidecar",
            serde_json::json!({ "clip": clip, "action": "save" }),
        ));
        assert!(sidecar_path(&clip_path).is_file());
        let saved_raw = f
            .editor
            .project()
            .media("m1")
            .unwrap()
            .info
            .video
            .as_ref()
            .unwrap()
            .raw
            .as_ref()
            .unwrap();
        assert_eq!(saved_raw.exposure, 1.5);
        assert_eq!(saved_raw.iso, Some(1600));
        assert_eq!(saved_raw.color_temp, 4400.0);
        assert_eq!(saved_raw.tint, -6.0);

        f.ok(req("raw.reset", serde_json::json!({ "clips": [clip] })));
        let reloaded = f
            .ok(req(
                "raw.sidecar",
                serde_json::json!({ "clip": clip, "action": "reload" }),
            ))
            .result;
        assert_eq!(reloaded["settings"]["exposure"], 1.5);
        assert_eq!(reloaded["settings"]["iso"], 1600);
        assert_eq!(reloaded["settings"]["color_temp"], 4400.0);
    }

    #[test]
    fn grade_clear_camera_raw_palette_resets_clip_override() {
        use crate::test_support::{Fixture, media_info};

        let mut info = media_info(2.0, crate::time::Rational::new(24, 1).unwrap(), false);
        info.video.as_mut().unwrap().raw = Some(sample_dng_info());
        let mut f = Fixture::new(&[]);
        f.env = f.env.with("/shoot/A002.dng", info);
        f.ok(req(
            "media.add",
            serde_json::json!({ "paths": ["/shoot/A002.dng"] }),
        ));
        let clip = f.append("m1", 0, 24);
        f.ok(req(
            "raw.set",
            serde_json::json!({
                "clips": [clip],
                "decode_using": "clip",
                "cinema_dng": { "exposure": -1.5 }
            }),
        ));
        f.ok(req(
            "grade.clear",
            serde_json::json!({ "clips": [clip], "palette": "camera_raw" }),
        ));
        let got = f
            .ok(req("raw.get", serde_json::json!({ "clip": clip })))
            .result;
        assert!(got["raw"].is_null());
    }
}
