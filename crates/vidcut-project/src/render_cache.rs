use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Retime, Upscale, Upscaler};

/// How this computer makes the render cache of the project that is open
/// (`project.set` `render_cache`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RenderCachePrefs {
    /// The running app renders the cache while nothing happens: no edit,
    /// play, seek or drag.
    pub background: bool,
    /// How long nothing happens before the background render starts, in
    /// seconds, from 1 to 30.
    pub after_secs: u32,
    /// The User mode renders transitions.
    pub transitions: bool,
    /// The User mode renders opacity and composite modes.
    pub composites: bool,
    /// The User mode renders AI Upscale and the AI Retime Processes.
    pub ai: bool,
    /// The codec of the cache files. A chosen codec goes to the encoder as
    /// it is. When no encoder here makes it, the cache stays empty.
    pub codec: CacheCodec,
}

/// The codec of the render cache files (decision D98).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CacheCodec {
    /// With proxies on, the codec and the quality of proxies. With proxies
    /// off, ProRes 422 HQ, or HEVC or AV1 at a high quality on the GPU: the
    /// first that the GPU makes and plays.
    #[default]
    Auto,
    /// Uncompressed 16-bit Float: RGB in half floats, with the alpha of a
    /// clip that has one. It keeps the values below 0 and above 1. In
    /// software.
    Float16,
    /// ProRes 422 Proxy. On Apple's ProRes hardware (VideoToolbox) when
    /// there is one, else on the GPU through Vulkan, else in software.
    ProresProxy,
    /// ProRes 422 LT, made as ProRes 422 Proxy is.
    ProresLt,
    /// ProRes 422, made as ProRes 422 Proxy is.
    #[serde(rename = "prores_422")]
    Prores422,
    /// ProRes 422 HQ, made as ProRes 422 Proxy is.
    ProresHq,
    /// ProRes 4444, 10-bit 4:4:4. On Apple's ProRes hardware when it takes
    /// 4:4:4, else in software.
    #[serde(rename = "prores_4444")]
    Prores4444,
    /// ProRes 4444 XQ, 10-bit 4:4:4, in software.
    #[serde(rename = "prores_4444_xq")]
    Prores4444Xq,
    /// DNxHR LB, 8-bit 4:2:2, in software. An HDR timeline gets no cache.
    DnxhrLb,
    /// DNxHR SQ, 8-bit 4:2:2, in software. An HDR timeline gets no cache.
    DnxhrSq,
    /// DNxHR HQ, 8-bit 4:2:2, in software. An HDR timeline gets no cache.
    DnxhrHq,
    /// DNxHR HQX, 10-bit 4:2:2, in software.
    DnxhrHqx,
    /// DNxHR 444, 10-bit 4:4:4, in software.
    #[serde(rename = "dnxhr_444")]
    Dnxhr444,
    /// HEVC at a high quality: on a hardware encoder when there is one, else
    /// with x265.
    Hevc,
    /// AV1 at a high quality: on a hardware encoder when there is one, else
    /// with SVT-AV1.
    Av1,
}

impl CacheCodec {
    pub const ALL: [CacheCodec; 15] = [
        Self::Auto,
        Self::Float16,
        Self::ProresProxy,
        Self::ProresLt,
        Self::Prores422,
        Self::ProresHq,
        Self::Prores4444,
        Self::Prores4444Xq,
        Self::DnxhrLb,
        Self::DnxhrSq,
        Self::DnxhrHq,
        Self::DnxhrHqx,
        Self::Dnxhr444,
        Self::Hevc,
        Self::Av1,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Float16 => "Uncompressed 16-bit Float",
            Self::ProresProxy => "ProRes 422 Proxy",
            Self::ProresLt => "ProRes 422 LT",
            Self::Prores422 => "ProRes 422",
            Self::ProresHq => "ProRes 422 HQ",
            Self::Prores4444 => "ProRes 4444",
            Self::Prores4444Xq => "ProRes 4444 XQ",
            Self::DnxhrLb => "DNxHR LB",
            Self::DnxhrSq => "DNxHR SQ",
            Self::DnxhrHq => "DNxHR HQ",
            Self::DnxhrHqx => "DNxHR HQX",
            Self::Dnxhr444 => "DNxHR 444",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Float16 => "float16",
            Self::ProresProxy => "prores_proxy",
            Self::ProresLt => "prores_lt",
            Self::Prores422 => "prores_422",
            Self::ProresHq => "prores_hq",
            Self::Prores4444 => "prores_4444",
            Self::Prores4444Xq => "prores_4444_xq",
            Self::DnxhrLb => "dnxhr_lb",
            Self::DnxhrSq => "dnxhr_sq",
            Self::DnxhrHq => "dnxhr_hq",
            Self::DnxhrHqx => "dnxhr_hqx",
            Self::Dnxhr444 => "dnxhr_444",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }
}

impl Default for RenderCachePrefs {
    fn default() -> Self {
        Self {
            background: true,
            after_secs: 5,
            transitions: false,
            composites: false,
            ai: true,
            codec: CacheCodec::Auto,
        }
    }
}

/// The codec proxies are made with (decision D41).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProxyCodec {
    /// The first of DNxHR LB, ProRes Proxy, AV1, HEVC and H.264 that the
    /// GPU makes and plays. Else the first the GPU plays, else the first it
    /// makes, else DNxHR LB in software. ProRes Proxy comes before AV1 and
    /// HEVC: every frame is a keyframe, and a Mac's GPU and NVIDIA's make it
    /// and show its frames from GPU memory.
    #[default]
    Auto,
    /// DNxHR LB: every frame a keyframe, the files many times larger. At
    /// least 256×120.
    Dnxhr,
    /// ProRes 422 Proxy: every frame a keyframe, the files many times larger.
    /// On Apple's ProRes hardware (VideoToolbox) when there is one, else on
    /// the GPU through Vulkan (FFmpeg 8.1 and later). A 4:2:2 source keeps
    /// its color. Where Apple's hardware takes no 4:2:2, its pictures are
    /// 4:2:0, and `preferences.get` names it `ProRes Proxy from 4:2:0`.
    Prores,
    /// AV1: on a hardware encoder when there is one, else with SVT-AV1.
    /// 10-bit for a 10-bit source where the encoder takes it.
    Av1,
    /// HEVC: on a hardware encoder when there is one (NVENC, AMF, VAAPI,
    /// QSV, VideoToolbox), else with x265. 10-bit for a 10-bit source where
    /// the encoder takes it.
    Hevc,
    /// H.264: on a hardware encoder when there is one, else with x264.
    H264,
}

impl ProxyCodec {
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dnxhr => "dnxhr",
            Self::Prores => "prores",
            Self::Av1 => "av1",
            Self::Hevc => "hevc",
            Self::H264 => "h264",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "auto" => Some(Self::Auto),
            "dnxhr" => Some(Self::Dnxhr),
            "prores" => Some(Self::Prores),
            "av1" => Some(Self::Av1),
            "hevc" => Some(Self::Hevc),
            "h264" => Some(Self::H264),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    On,
    Effect,
    Media,
    Speed,
    Retime(Retime),
    AiRetime(Retime),
    Upscale(Upscaler),
    Transition,
    Opacity,
    Composite,
    Drops,
}

impl Reason {
    pub fn title(self) -> &'static str {
        match self {
            Self::On => "Render Cache On",
            Self::Effect => "Render Cache Effect",
            Self::Media => "Slow Media",
            Self::Speed => "Speed Change",
            Self::Retime(_) => "Retime Process",
            Self::AiRetime(_) => "AI Retime Process",
            Self::Upscale(_) => "AI Upscale",
            Self::Transition => "Transition",
            Self::Opacity => "Opacity",
            Self::Composite => "Composite Mode",
            Self::Drops => "Drops Frames",
        }
    }

    pub fn clip(self) -> bool {
        matches!(
            self,
            Self::On
                | Self::Effect
                | Self::Media
                | Self::Speed
                | Self::Retime(_)
                | Self::AiRetime(_)
                | Self::Upscale(_)
        )
    }

    pub fn user(self, prefs: &RenderCachePrefs) -> bool {
        match self {
            Self::On | Self::Effect => true,
            Self::Transition => prefs.transitions,
            Self::Opacity | Self::Composite => prefs.composites,
            Self::AiRetime(_) | Self::Upscale(_) => prefs.ai,
            Self::Media | Self::Speed | Self::Retime(_) | Self::Drops => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub start: i64,
    pub frames: i64,
    pub reasons: Vec<Reason>,
    pub cached: Vec<(i64, i64)>,
    pub upscales: Vec<Upscale>,
    pub retimes: Vec<Retime>,
}

impl Part {
    pub fn cached_frames(&self) -> i64 {
        self.cached.iter().map(|(a, b)| b - a).sum()
    }

    pub fn holds(&self, frame: i64) -> bool {
        (self.start..self.start + self.frames).contains(&frame)
    }

    pub fn has(&self, frame: i64) -> bool {
        self.cached.iter().any(|&(a, b)| (a..b).contains(&frame))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Made {
    Solid([u8; 3]),
    Generated,
    Still,
    Source(Option<i64>),
    Between {
        retime: Retime,
        frames: [Option<i64>; 2],
        at: f64,
        took: Duration,
    },
    Nearer {
        retime: Retime,
        frame: Option<i64>,
        at: f64,
    },
    Smooth {
        retime: Retime,
        at: f64,
        took: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Upscaled {
    pub upscaler: Upscaler,
    pub sizes: Option<[(u32, u32); 2]>,
}

pub type Making = (Made, Option<Upscaled>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeRecord {
    pub written: u64,
    pub frames: Vec<Vec<Option<Making>>>,
}
