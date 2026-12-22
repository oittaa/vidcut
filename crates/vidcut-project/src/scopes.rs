use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub label: String,
    pub at: [f32; 2],
    pub align: [f32; 2],
    pub shift: [f32; 2],
    pub color: Option<[u8; 3]>,
}

pub const CURVE_HIST_BINS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotsOf {
    Clip(crate::model::ClipId),
    Timeline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotsWanted {
    pub of: ShotsOf,
    pub height: u32,
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveHistWanted {
    pub of: ShotsOf,
    pub node: u32,
    pub output: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurveHistogramBins {
    pub rgb_y: [[f32; CURVE_HIST_BINS]; 4],
    pub hue: [f32; CURVE_HIST_BINS],
    pub sat: [f32; CURVE_HIST_BINS],
}

/// The scopes that the viewer shows. Each reads the picture of the viewer,
/// in the timeline color space. A scope that is off does no work.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Scopes {
    /// The luma of each column of the picture.
    pub waveform: bool,
    /// The red, green and blue of each column of the picture, side by side.
    pub parade: bool,
    /// The hue and the saturation of the picture: Cb across, Cr up.
    pub vectorscope: bool,
    /// How many pixels have each value, one band for each channel.
    pub histogram: bool,
    /// The chromaticity of the picture against the gamut of the timeline.
    pub chromaticity: bool,
    /// The scale at the left of the Waveform and the Parade.
    pub scale: ScopeScale,
    /// Video Level Scopes: the Waveform and the Parade show black at code
    /// 64 and white at code 940 of the 10-bit scale. Off: Data Level
    /// Scopes, black at 0 and white at 1023. The picture does not change.
    pub video_levels: bool,
    /// Low Pass Filter across all scopes to smooth high-frequency noise.
    pub low_pass: bool,
    /// What the Waveform shows.
    pub waveform_mode: WaveformMode,
    /// In RGB mode, the Waveform shows red.
    pub waveform_red: bool,
    /// In RGB mode, the Waveform shows green.
    pub waveform_green: bool,
    /// In RGB mode, the Waveform shows blue.
    pub waveform_blue: bool,
    /// Colorize the Waveform trace.
    pub waveform_colorize: bool,
    /// Draw unfiltered peak extents on the Waveform.
    pub waveform_extents: bool,
    /// Waveform trace brightness, from 0 to 1.
    pub waveform_brightness: f64,
    /// Waveform graticule brightness, from 0 to 1.
    pub waveform_graticule: f64,
    /// What the Parade shows side by side.
    pub parade_mode: ParadeMode,
    /// Colorize the Parade channels.
    pub parade_colorize: bool,
    /// Draw unfiltered peak extents on the Parade.
    pub parade_extents: bool,
    /// Parade trace brightness, from 0 to 1.
    pub parade_brightness: f64,
    /// Parade graticule brightness, from 0 to 1.
    pub parade_graticule: f64,
    /// The Vectorscope shows a line at the skin tone angle.
    pub skin_tone: bool,
    /// Colorize the Vectorscope trace by chroma hue.
    pub vectorscope_colorize: bool,
    /// Draw unfiltered outer chroma extents on the Vectorscope.
    pub vectorscope_extents: bool,
    /// Vectorscope trace brightness, from 0 to 1.
    pub vectorscope_brightness: f64,
    /// Vectorscope graticule brightness, from 0 to 1.
    pub vectorscope_graticule: f64,
    /// Zoom the Vectorscope to 200%.
    pub vectorscope_zoom: bool,
    /// Show the Vectorscope outer circle, crosshairs and targets.
    pub vectorscope_show_graticule: bool,
    /// Tonal range of pixels plotted in the Vectorscope.
    pub vectorscope_tone: VectorscopeTone,
    /// Upper luma limit of the Vectorscope Low range, from 0 to 1.
    pub vectorscope_low: f64,
    /// Lower luma limit of the Vectorscope High range, from 0 to 1.
    pub vectorscope_high: f64,
    /// The bands of the Histogram.
    pub histogram_mode: HistogramMode,
    /// Histogram vertical gain, from 0 to 1.
    pub histogram_gain: f64,
    /// Histogram graticule brightness, from 0 to 1.
    pub histogram_graticule: f64,
    /// The graph of the CIE Chromaticity scope.
    pub chromaticity_mode: ChromaticityMode,
    /// Additional comparison gamut triangle on the CIE Chromaticity scope.
    pub chromaticity_gamut: ChromaticityGamut,
    /// CIE Chromaticity trace brightness, from 0 to 1.
    pub chromaticity_brightness: f64,
    /// CIE Chromaticity graticule brightness, from 0 to 1.
    pub chromaticity_graticule: f64,
    /// Zoom the CIE Chromaticity graph to 200%.
    pub chromaticity_zoom: bool,
    /// Show the CIE Chromaticity grid, ticks and axis labels.
    pub chromaticity_show_graticule: bool,
}

impl Default for Scopes {
    fn default() -> Self {
        Self {
            waveform: false,
            parade: false,
            vectorscope: false,
            histogram: false,
            chromaticity: false,
            scale: ScopeScale::default(),
            video_levels: false,
            low_pass: false,
            waveform_mode: WaveformMode::default(),
            waveform_red: true,
            waveform_green: true,
            waveform_blue: true,
            waveform_colorize: true,
            waveform_extents: false,
            waveform_brightness: 0.5,
            waveform_graticule: 0.5,
            parade_mode: ParadeMode::default(),
            parade_colorize: true,
            parade_extents: false,
            parade_brightness: 0.5,
            parade_graticule: 0.5,
            skin_tone: false,
            vectorscope_colorize: true,
            vectorscope_extents: false,
            vectorscope_brightness: 0.5,
            vectorscope_graticule: 0.5,
            vectorscope_zoom: false,
            vectorscope_show_graticule: true,
            vectorscope_tone: VectorscopeTone::default(),
            vectorscope_low: 0.3,
            vectorscope_high: 0.7,
            histogram_mode: HistogramMode::default(),
            histogram_gain: 0.5,
            histogram_graticule: 0.5,
            chromaticity_mode: ChromaticityMode::default(),
            chromaticity_gamut: ChromaticityGamut::default(),
            chromaticity_brightness: 0.5,
            chromaticity_graticule: 0.5,
            chromaticity_zoom: false,
            chromaticity_show_graticule: true,
        }
    }
}

/// What the Waveform shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaveformMode {
    /// Luma.
    Y,
    /// The two color differences over one another. No color difference is
    /// at the middle of the scale.
    Cbcr,
    /// Red, green and blue over one another, each in its color.
    #[default]
    Rgb,
}

impl WaveformMode {
    pub const ALL: [Self; 3] = [Self::Y, Self::Cbcr, Self::Rgb];

    pub fn name(self) -> &'static str {
        match self {
            Self::Y => "Y",
            Self::Cbcr => "CbCr",
            Self::Rgb => "RGB",
        }
    }
}

/// The graph of the CIE Chromaticity scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChromaticityMode {
    /// CIE 1931 xy.
    #[default]
    Xy,
    /// CIE 1976 u'v'.
    Uv,
}

impl ChromaticityMode {
    pub const ALL: [Self; 2] = [Self::Xy, Self::Uv];

    pub fn name(self) -> &'static str {
        match self {
            Self::Xy => "CIE 1931 xy",
            Self::Uv => "CIE 1976 uv",
        }
    }
}

/// Additional comparison gamut overlay on the CIE Chromaticity scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChromaticityGamut {
    #[default]
    None,
    Rec709,
    P3D65,
    P3Dci,
    Rec2020,
    AcesAp1,
    AcesAp0,
}

impl ChromaticityGamut {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Rec709,
        Self::P3D65,
        Self::P3Dci,
        Self::Rec2020,
        Self::AcesAp1,
        Self::AcesAp0,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Rec709 => "Rec.709 (D65)",
            Self::P3D65 => "P3 (D65)",
            Self::P3Dci => "P3 (DCI)",
            Self::Rec2020 => "Rec.2020 (D65)",
            Self::AcesAp1 => "ACEScg (AP1)",
            Self::AcesAp0 => "ACES (AP0)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Rec709 => "Rec.709",
            Self::P3D65 | Self::P3Dci => "P3",
            Self::Rec2020 => "Rec.2020",
            Self::AcesAp1 => "AP1",
            Self::AcesAp0 => "AP0",
        }
    }
}

/// Which tonal range of pixels the Vectorscope plots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VectorscopeTone {
    #[default]
    All,
    Low,
    Mid,
    High,
}

impl VectorscopeTone {
    pub const ALL: [Self; 4] = [Self::All, Self::Low, Self::Mid, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Low => "Low",
            Self::Mid => "Mid",
            Self::High => "High",
        }
    }
}

/// The bands of the Histogram, from top to bottom.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistogramMode {
    /// Red, green and blue.
    #[default]
    Rgb,
    /// Luma, red, green and blue.
    Yrgb,
}

impl HistogramMode {
    pub const ALL: [Self; 2] = [Self::Rgb, Self::Yrgb];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Yrgb => "YRGB",
        }
    }
}

/// What the Parade shows side by side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParadeMode {
    /// Red, green and blue.
    #[default]
    Rgb,
    /// Luma, red, green and blue.
    Yrgb,
    /// Luma and the two color differences. No color difference is at the
    /// middle of the scale.
    Ycbcr,
}

impl ParadeMode {
    pub const ALL: [Self; 3] = [Self::Rgb, Self::Yrgb, Self::Ycbcr];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Yrgb => "YRGB",
            Self::Ycbcr => "YCbCr",
        }
    }
}

/// The scale of the Waveform and the Parade. Each one spans the full range
/// of the code values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeScale {
    /// Code values from 0 to 1023.
    #[default]
    TenBit,
    /// Code values from 0 to 4095.
    TwelveBit,
    /// 0 to 100 percent.
    Percent,
    /// 0 to 700 millivolts.
    Millivolts,
    /// Nits of the PQ curve. On an HLG timeline, nits of the HLG curve.
    Hdr,
}

impl ScopeScale {
    pub const ALL: [Self; 5] = [
        Self::TenBit,
        Self::TwelveBit,
        Self::Percent,
        Self::Millivolts,
        Self::Hdr,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::TenBit => "10-bit",
            Self::TwelveBit => "12-bit",
            Self::Percent => "Percentage",
            Self::Millivolts => "mV",
            Self::Hdr => "HDR (ST.2084/HLG)",
        }
    }
}

/// One scope of the viewer picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Waveform,
    Parade,
    Vectorscope,
    Histogram,
    Chromaticity,
}

impl Scope {
    pub const ALL: [Self; 5] = [
        Self::Waveform,
        Self::Parade,
        Self::Vectorscope,
        Self::Histogram,
        Self::Chromaticity,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Waveform => "waveform",
            Self::Parade => "parade",
            Self::Vectorscope => "vectorscope",
            Self::Histogram => "histogram",
            Self::Chromaticity => "chromaticity",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Waveform => "Waveform",
            Self::Parade => "Parade",
            Self::Vectorscope => "Vectorscope",
            Self::Histogram => "Histogram",
            Self::Chromaticity => "CIE Chromaticity",
        }
    }
}

impl Scopes {
    pub fn has(self, scope: Scope) -> bool {
        match scope {
            Scope::Waveform => self.waveform,
            Scope::Parade => self.parade,
            Scope::Vectorscope => self.vectorscope,
            Scope::Histogram => self.histogram,
            Scope::Chromaticity => self.chromaticity,
        }
    }

    pub fn on(self) -> Vec<Scope> {
        Scope::ALL.into_iter().filter(|&s| self.has(s)).collect()
    }

    pub fn reset_patch(scope: Scope) -> ScopesPatch {
        let usual = Self::default();
        match scope {
            Scope::Waveform => ScopesPatch {
                waveform_red: Some(usual.waveform_red),
                waveform_green: Some(usual.waveform_green),
                waveform_blue: Some(usual.waveform_blue),
                waveform_colorize: Some(usual.waveform_colorize),
                waveform_extents: Some(usual.waveform_extents),
                waveform_brightness: Some(usual.waveform_brightness),
                waveform_graticule: Some(usual.waveform_graticule),
                ..ScopesPatch::default()
            },
            Scope::Parade => ScopesPatch {
                parade_colorize: Some(usual.parade_colorize),
                parade_extents: Some(usual.parade_extents),
                parade_brightness: Some(usual.parade_brightness),
                parade_graticule: Some(usual.parade_graticule),
                ..ScopesPatch::default()
            },
            Scope::Vectorscope => ScopesPatch {
                skin_tone: Some(usual.skin_tone),
                vectorscope_colorize: Some(usual.vectorscope_colorize),
                vectorscope_extents: Some(usual.vectorscope_extents),
                vectorscope_brightness: Some(usual.vectorscope_brightness),
                vectorscope_graticule: Some(usual.vectorscope_graticule),
                vectorscope_zoom: Some(usual.vectorscope_zoom),
                vectorscope_show_graticule: Some(usual.vectorscope_show_graticule),
                vectorscope_tone: Some(usual.vectorscope_tone),
                vectorscope_low: Some(usual.vectorscope_low),
                vectorscope_high: Some(usual.vectorscope_high),
                ..ScopesPatch::default()
            },
            Scope::Histogram => ScopesPatch {
                histogram_gain: Some(usual.histogram_gain),
                histogram_graticule: Some(usual.histogram_graticule),
                ..ScopesPatch::default()
            },
            Scope::Chromaticity => ScopesPatch {
                chromaticity_gamut: Some(usual.chromaticity_gamut),
                chromaticity_brightness: Some(usual.chromaticity_brightness),
                chromaticity_graticule: Some(usual.chromaticity_graticule),
                chromaticity_zoom: Some(usual.chromaticity_zoom),
                chromaticity_show_graticule: Some(usual.chromaticity_show_graticule),
                ..ScopesPatch::default()
            },
        }
    }

    pub fn patched(self, patch: &ScopesPatch) -> Self {
        Self {
            waveform: patch.waveform.unwrap_or(self.waveform),
            parade: patch.parade.unwrap_or(self.parade),
            vectorscope: patch.vectorscope.unwrap_or(self.vectorscope),
            histogram: patch.histogram.unwrap_or(self.histogram),
            chromaticity: patch.chromaticity.unwrap_or(self.chromaticity),
            scale: patch.scale.unwrap_or(self.scale),
            video_levels: patch.video_levels.unwrap_or(self.video_levels),
            low_pass: patch.low_pass.unwrap_or(self.low_pass),
            waveform_mode: patch.waveform_mode.unwrap_or(self.waveform_mode),
            waveform_red: patch.waveform_red.unwrap_or(self.waveform_red),
            waveform_green: patch.waveform_green.unwrap_or(self.waveform_green),
            waveform_blue: patch.waveform_blue.unwrap_or(self.waveform_blue),
            waveform_colorize: patch.waveform_colorize.unwrap_or(self.waveform_colorize),
            waveform_extents: patch.waveform_extents.unwrap_or(self.waveform_extents),
            waveform_brightness: patch
                .waveform_brightness
                .unwrap_or(self.waveform_brightness),
            waveform_graticule: patch.waveform_graticule.unwrap_or(self.waveform_graticule),
            parade_mode: patch.parade_mode.unwrap_or(self.parade_mode),
            parade_colorize: patch.parade_colorize.unwrap_or(self.parade_colorize),
            parade_extents: patch.parade_extents.unwrap_or(self.parade_extents),
            parade_brightness: patch.parade_brightness.unwrap_or(self.parade_brightness),
            parade_graticule: patch.parade_graticule.unwrap_or(self.parade_graticule),
            skin_tone: patch.skin_tone.unwrap_or(self.skin_tone),
            vectorscope_colorize: patch
                .vectorscope_colorize
                .unwrap_or(self.vectorscope_colorize),
            vectorscope_extents: patch
                .vectorscope_extents
                .unwrap_or(self.vectorscope_extents),
            vectorscope_brightness: patch
                .vectorscope_brightness
                .unwrap_or(self.vectorscope_brightness),
            vectorscope_graticule: patch
                .vectorscope_graticule
                .unwrap_or(self.vectorscope_graticule),
            vectorscope_zoom: patch.vectorscope_zoom.unwrap_or(self.vectorscope_zoom),
            vectorscope_show_graticule: patch
                .vectorscope_show_graticule
                .unwrap_or(self.vectorscope_show_graticule),
            vectorscope_tone: patch.vectorscope_tone.unwrap_or(self.vectorscope_tone),
            vectorscope_low: patch.vectorscope_low.unwrap_or(self.vectorscope_low),
            vectorscope_high: patch.vectorscope_high.unwrap_or(self.vectorscope_high),
            histogram_mode: patch.histogram_mode.unwrap_or(self.histogram_mode),
            histogram_gain: patch.histogram_gain.unwrap_or(self.histogram_gain),
            histogram_graticule: patch
                .histogram_graticule
                .unwrap_or(self.histogram_graticule),
            chromaticity_mode: patch.chromaticity_mode.unwrap_or(self.chromaticity_mode),
            chromaticity_gamut: patch.chromaticity_gamut.unwrap_or(self.chromaticity_gamut),
            chromaticity_brightness: patch
                .chromaticity_brightness
                .unwrap_or(self.chromaticity_brightness),
            chromaticity_graticule: patch
                .chromaticity_graticule
                .unwrap_or(self.chromaticity_graticule),
            chromaticity_zoom: patch.chromaticity_zoom.unwrap_or(self.chromaticity_zoom),
            chromaticity_show_graticule: patch
                .chromaticity_show_graticule
                .unwrap_or(self.chromaticity_show_graticule),
        }
    }
}

/// Patch for [`Scopes`]: omitted fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<ScopeScale>,
    /// Video Level Scopes: black at code 64 and white at code 940.
    /// `false` is Data Level Scopes, the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_levels: Option<bool>,
    /// Low Pass Filter across all scopes to smooth high-frequency noise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_pass: Option<bool>,
    /// What the Waveform shows: `y`, `cbcr` or `rgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_mode: Option<WaveformMode>,
    /// In RGB mode, the Waveform shows red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_red: Option<bool>,
    /// In RGB mode, the Waveform shows green.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_green: Option<bool>,
    /// In RGB mode, the Waveform shows blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_blue: Option<bool>,
    /// Colorize the Waveform trace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_colorize: Option<bool>,
    /// Draw unfiltered peak extents on the Waveform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_extents: Option<bool>,
    /// Waveform trace brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_brightness: Option<f64>,
    /// Waveform graticule brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_graticule: Option<f64>,
    /// What the Parade shows side by side: `rgb`, `yrgb` or `ycbcr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade_mode: Option<ParadeMode>,
    /// Colorize the Parade channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade_colorize: Option<bool>,
    /// Draw unfiltered peak extents on the Parade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade_extents: Option<bool>,
    /// Parade trace brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade_brightness: Option<f64>,
    /// Parade graticule brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parade_graticule: Option<f64>,
    /// The Vectorscope shows a line at the skin tone angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_tone: Option<bool>,
    /// Colorize the Vectorscope trace by chroma hue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_colorize: Option<bool>,
    /// Draw unfiltered outer chroma extents on the Vectorscope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_extents: Option<bool>,
    /// Vectorscope trace brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_brightness: Option<f64>,
    /// Vectorscope graticule brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_graticule: Option<f64>,
    /// Zoom the Vectorscope to 200%.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_zoom: Option<bool>,
    /// Show the Vectorscope outer circle, crosshairs and targets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_show_graticule: Option<bool>,
    /// Tonal range of pixels plotted in the Vectorscope: `all`, `low`, `mid` or `high`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_tone: Option<VectorscopeTone>,
    /// Upper luma limit of the Vectorscope Low range, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_low: Option<f64>,
    /// Lower luma limit of the Vectorscope High range, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectorscope_high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram: Option<bool>,
    /// The bands of the Histogram: `rgb` or `yrgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram_mode: Option<HistogramMode>,
    /// Histogram vertical gain, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram_gain: Option<f64>,
    /// Histogram graticule brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram_graticule: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity: Option<bool>,
    /// The graph of the CIE Chromaticity scope: `xy` or `uv`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_mode: Option<ChromaticityMode>,
    /// Additional comparison gamut triangle on the CIE Chromaticity scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_gamut: Option<ChromaticityGamut>,
    /// CIE Chromaticity trace brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_brightness: Option<f64>,
    /// CIE Chromaticity graticule brightness, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_graticule: Option<f64>,
    /// Zoom the CIE Chromaticity graph to 200%.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_zoom: Option<bool>,
    /// Show the CIE Chromaticity grid, ticks and axis labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromaticity_show_graticule: Option<bool>,
}
