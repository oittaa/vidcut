use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Head,
    Tail,
}

/// Where a dissolve goes about its edit (decision D50).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    /// Centered on it, an odd length's middle frame before it.
    #[default]
    Center,
    /// Starting on it.
    Start,
    /// Ending on it.
    End,
}

/// What `clip.normalize` measures and the levels it aims at (decision D80).
/// The loudness modes all measure integrated loudness (ITU-R BS.1770, with
/// its gates), in LUFS; they differ in their target and their peak limit.
/// "fixed" values can't be changed; the others are defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NormalizeMode {
    /// The highest sample, in dBFS. Target -9.
    SamplePeak,
    /// The highest true peak, between the samples too, in dBTP. Target -2.
    TruePeak,
    /// Loudness, target -23 LUFS, no peak limit.
    #[serde(rename = "bs1770_1")]
    Bs1770v1,
    /// Loudness, target -23 LUFS, peak limit -2 dBTP.
    #[serde(rename = "bs1770_4")]
    Bs1770v4,
    /// ATSC A/85: -24 LUFS and -2 dBTP, fixed.
    AtscA85,
    /// EBU R128: -23 LUFS fixed, peak limit -1 dBTP.
    EbuR128,
    /// OP-59: -24 LUFS and -2 dBTP, fixed.
    Op59,
    /// TR-B32: -24 LUFS and -1 dBTP, fixed.
    TrB32,
    /// AGCOM 219/09/CSP: -24 LUFS and -2 dBTP, fixed.
    Agcom,
    /// Netflix: -27 LUFS and -2 dBTP, fixed.
    Netflix,
    /// YouTube: -14 LUFS and -1 dBTP, fixed.
    #[default]
    Youtube,
    /// Disney, stereo: -24 LUFS fixed, no peak limit.
    DisneyStereo,
    /// Disney, 5.1 and up: -27 LUFS and -2 dBTP, fixed.
    DisneySurround,
    /// Tencent Video: target -16 LUFS, peak limit -2 dBTP.
    TencentVideo,
}

impl NormalizeMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::SamplePeak => "sample_peak",
            Self::TruePeak => "true_peak",
            Self::Bs1770v1 => "bs1770_1",
            Self::Bs1770v4 => "bs1770_4",
            Self::AtscA85 => "atsc_a85",
            Self::EbuR128 => "ebu_r128",
            Self::Op59 => "op59",
            Self::TrB32 => "tr_b32",
            Self::Agcom => "agcom",
            Self::Netflix => "netflix",
            Self::Youtube => "youtube",
            Self::DisneyStereo => "disney_stereo",
            Self::DisneySurround => "disney_surround",
            Self::TencentVideo => "tencent_video",
        }
    }
}

/// A skew of keyframes inside a Shape Box: maps points in `[from_t, from_v]`
/// bilinearly into the quadrilateral given by `corners`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeySkew {
    /// Timeline frames `[left, right]` of the box before the skew.
    pub from_t: [f64; 2],
    /// Values `[bottom, top]` of the box before the skew.
    pub from_v: [f64; 2],
    /// Corners `[top_left, top_right, bottom_left, bottom_right]` after the
    /// skew, each `[time, value]`.
    pub corners: [[f64; 2]; 4],
}

/// The channels of a printer point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrinterColor {
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Green and blue.
    Cyan,
    /// Red and blue.
    Magenta,
    /// Red and green.
    Yellow,
    /// Red, green and blue.
    Master,
}

impl PrinterColor {
    pub fn channels(self) -> [f64; 3] {
        match self {
            Self::Red => [1.0, 0.0, 0.0],
            Self::Green => [0.0, 1.0, 0.0],
            Self::Blue => [0.0, 0.0, 1.0],
            Self::Cyan => [0.0, 1.0, 1.0],
            Self::Magenta => [1.0, 0.0, 1.0],
            Self::Yellow => [1.0, 1.0, 0.0],
            Self::Master => [1.0; 3],
        }
    }
}
