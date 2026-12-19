use serde::{Deserialize, Serialize};
use vidcut_project::model::{RenderCache, Retime, Upscale, Upscaler};
use vidcut_project::render_cache::{Part, Reason};
use vidcut_project::when;

type Group = (&'static str, Vec<(&'static str, String)>);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStats {
    pub decoding: Option<DecodingStats>,
    pub picture: Option<PictureStats>,
    pub made: Option<MadeStats>,
    pub render_cache: Option<String>,
    pub upscale: Option<UpscaleStats>,
    pub retime: Option<RetimeStats>,
    pub viewer: Option<ViewerStats>,
    pub playback: PlaybackStats,
    pub kept: KeptStats,
    pub sound: SoundStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodingStats {
    pub codec: String,
    pub profile: Option<String>,
    pub fps: Option<f64>,
    pub interlaced: bool,
    pub rotation: u16,
    pub decoder: String,
    pub runs_on: String,
    pub why_cpu: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureStats {
    pub frame: i64,
    pub exact: bool,
    pub size: [u32; 2],
    pub layout: String,
    pub matrix: String,
    pub range: String,
    pub hdr: Option<String>,
    pub memory: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeStats {
    pub layers: Vec<LayerMade>,
    pub written: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerMade {
    pub secs_ago: Option<f64>,
    pub source: String,
    pub retime: Option<String>,
    pub smooth_cut: Option<String>,
    pub upscaler: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpscaleStats {
    pub upscaler: Option<String>,
    pub runs_on: Option<String>,
    pub sizes: Option<String>,
    pub state: Option<String>,
    pub last: Option<String>,
    #[serde(skip)]
    pub scale: Option<Upscale>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetimeStats {
    pub process: String,
    pub runs_on: Option<String>,
    pub last: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpStats {
    pub shown: Option<TwoUpShown>,
    pub asked: u64,
    pub passed_over: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpShown {
    pub mode: String,
    pub cells: Vec<Option<TwoUpCell>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpCell {
    pub frame: i64,
    pub source_frame: i64,
    pub exact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerStats {
    pub size: [u32; 2],
    pub shown: Option<String>,
    pub backend: String,
    pub gpu: String,
    pub driver: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackStats {
    pub frames: u64,
    pub late: u64,
    pub skipped: u64,
    pub copied_down: CopiedStats,
    pub copied_up: CopiedStats,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopiedStats {
    pub frames: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptStats {
    pub ahead: usize,
    pub behind: usize,
    pub pictures: usize,
    pub memory_mb: [usize; 2],
    pub video_mb: [usize; 2],
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundStats {
    pub device: String,
    pub rate: u32,
    pub channels: u16,
    pub latency_ms: Option<f64>,
}

impl PlayerStats {
    pub fn with_cache(mut self, mode: RenderCache, line: &[Part], now_ms: u64) -> Self {
        let Some(frame) = self.picture.as_ref().map(|p| p.frame) else {
            return self;
        };
        let written = self.made.as_ref().and_then(|m| m.written);
        self.render_cache = cache_row(mode, line, frame, written, now_ms);
        let part = line.iter().find(|p| p.holds(frame));
        let shown = self.upscale.as_ref().and_then(|s| s.scale);
        let made = part.and_then(|p| match shown {
            None if p.has(frame) => p.upscales.iter().find(|s| s.ai()),
            None => None,
            Some(s) => p
                .upscales
                .first()
                .filter(|b| b.ai() && s.upscaler == Upscaler::Classic),
        });
        if let Some(s) = made.filter(|_| !mode.is_off()) {
            self.upscale = Some(UpscaleStats::cached(*s));
        }
        let retime = part.and_then(|p| p.retimes.first());
        if let Some(r) = retime.filter(|_| self.retime.is_none() && !mode.is_off()) {
            self.retime = Some(RetimeStats::cached(*r));
        }
        self
    }

    pub fn groups(&self) -> Vec<Group> {
        let mut groups = Vec::new();
        if let Some(d) = &self.decoding {
            groups.push(("Decoding", d.rows()));
        }
        if let Some(p) = &self.picture {
            groups.push(("Picture", p.rows()));
        }
        let mut made = self.made.as_ref().map(MadeStats::rows).unwrap_or_default();
        if let Some(c) = &self.render_cache {
            made.push(("Render Cache", c.clone()));
        }
        if !made.is_empty() {
            groups.push(("How It Was Made", made));
        }
        if let Some(s) = &self.upscale {
            groups.push(("Upscale", s.rows()));
        }
        if let Some(r) = &self.retime {
            groups.push(("Retime Process", r.rows()));
        }
        if let Some(v) = &self.viewer {
            groups.push(("Viewer", v.rows()));
        }
        groups.push(("Playback", self.playback.rows()));
        groups.push(("Kept", self.kept.rows()));
        groups.push(("Sound", self.sound.rows()));
        groups
    }
}

fn cache_row(
    mode: RenderCache,
    line: &[Part],
    frame: i64,
    written: Option<u64>,
    now_ms: u64,
) -> Option<String> {
    if mode.is_off() {
        return None;
    }
    Some(match line.iter().find(|p| p.holds(frame)) {
        None => "Not needed".into(),
        Some(p) if p.has(frame) => match written {
            Some(ms) => format!("Cached, written {}", when::ago(ms, now_ms)),
            None => "Cached".into(),
        },
        Some(p) => {
            format!("To render: {}", reason_names(&p.reasons).join(", "))
        }
    })
}

impl DecodingStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let codec = match &self.profile {
            Some(p) => format!("{} {p}", self.codec),
            None => self.codec.clone(),
        };
        let mut rows = vec![("Codec", codec)];
        if let Some(rate) = self.fps {
            rows.push(("Frame rate", format!("{} fps", fps(rate))));
        }
        if self.interlaced {
            rows.push(("Interlaced", "yes".into()));
        }
        if self.rotation != 0 {
            rows.push(("Turned", format!("{}°", self.rotation)));
        }
        rows.push(("Decoder", format!("FFmpeg's {}", self.decoder)));
        rows.push(("Runs on", self.runs_on.clone()));
        if let Some(why) = &self.why_cpu {
            rows.push(("Why the CPU", why.clone()));
        }
        rows
    }
}

impl PictureStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let frame = if self.exact {
            self.frame.to_string()
        } else {
            format!("{} (still decoding)", self.frame)
        };
        let mut rows = vec![
            ("Frame", frame),
            ("Size", format!("{}×{}", self.size[0], self.size[1])),
            ("Layout", self.layout.clone()),
            ("Colors", format!("{}, {} range", self.matrix, self.range)),
        ];
        if let Some(hdr) = &self.hdr {
            rows.push(("HDR", hdr.clone()));
        }
        rows.push(("Held in", self.memory.clone()));
        rows
    }
}

impl MadeStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        let n = self.layers.len();
        for (i, layer) in self.layers.iter().enumerate() {
            if n > 1 {
                rows.push(("Layer", format!("{} of {n}", i + 1)));
            }
            if let Some(secs) = layer.secs_ago {
                rows.push(("Made", format!("{secs:.1} s ago")));
            }
            rows.push(("Source", layer.source.clone()));
            for (label, fact) in [
                ("Retime", &layer.retime),
                ("Smooth Cut", &layer.smooth_cut),
                ("Upscaler", &layer.upscaler),
            ] {
                if let Some(f) = fact {
                    rows.push((label, f.clone()));
                }
            }
        }
        rows
    }
}

impl RetimeStats {
    fn cached(retime: Retime) -> Self {
        Self {
            process: format!("{}, from the render cache", retime.model_name()),
            runs_on: None,
            last: None,
        }
    }

    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![("Process", self.process.clone())];
        for (label, fact) in [("Runs on", &self.runs_on), ("Last made", &self.last)] {
            if let Some(f) = fact {
                rows.push((label, f.clone()));
            }
        }
        rows
    }
}

pub fn reason_names(reasons: &[Reason]) -> Vec<String> {
    reasons
        .iter()
        .map(|r| match r {
            Reason::Retime(x) | Reason::AiRetime(x) => {
                format!("Retime Process: {}", x.model_name())
            }
            Reason::Upscale(u) => format!("Upscale: {}", u.model_name()),
            r => r.title().to_string(),
        })
        .collect()
}

impl UpscaleStats {
    fn cached(s: Upscale) -> Self {
        Self {
            upscaler: Some(format!("{}, from the render cache", s.model_name())),
            scale: Some(s),
            ..Self::default()
        }
    }

    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        if let Some(u) = &self.upscaler {
            rows.push(("Upscaler", u.clone()));
        }
        for (label, fact) in [
            ("Runs on", &self.runs_on),
            ("Sizes", &self.sizes),
            ("State", &self.state),
            ("Last made", &self.last),
        ] {
            if let Some(f) = fact {
                rows.push((label, f.clone()));
            }
        }
        rows
    }
}

impl ViewerStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![("Size", format!("{}×{}", self.size[0], self.size[1]))];
        if let Some(shown) = &self.shown {
            rows.push(("Picture", shown.clone()));
        }
        rows.push(("Renderer", self.backend.clone()));
        rows.push(("GPU", self.gpu.clone()));
        if !self.driver.is_empty() {
            rows.push(("Driver", self.driver.clone()));
        }
        rows
    }
}

impl PlaybackStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let copied = |c: CopiedStats| format!("{} frames, {} MB", c.frames, c.bytes >> 20);
        vec![
            ("Shown", format!("{} frames", self.frames)),
            ("Late", self.late.to_string()),
            ("Skipped", self.skipped.to_string()),
            ("Copied down", copied(self.copied_down)),
            ("Copied up", copied(self.copied_up)),
        ]
    }
}

impl KeptStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let mb = |[used, budget]: [usize; 2]| format!("{used} of {budget} MB");
        let (memory, video) = if self.shared {
            let [[memory, budget], [video, _]] = [self.memory_mb, self.video_mb];
            (
                format!("{} of {budget} MB, video memory included", memory + video),
                format!("{video} MB"),
            )
        } else {
            (mb(self.memory_mb), mb(self.video_mb))
        };
        vec![
            ("Ahead", format!("{} pictures", self.ahead)),
            ("Behind", format!("{} pictures", self.behind)),
            ("All", format!("{} pictures", self.pictures)),
            ("Memory", memory),
            ("Video memory", video),
        ]
    }
}

impl SoundStats {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![
            ("Device", self.device.clone()),
            ("Rate", format!("{} Hz", self.rate)),
            ("Channels", self.channels.to_string()),
        ];
        if let Some(ms) = self.latency_ms {
            rows.push(("Latency", format!("{ms:.0} ms")));
        }
        rows
    }
}

fn fps(rate: f64) -> String {
    let text = format!("{rate:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_has_a_row_for_each_fact() {
        let sound = SoundStats {
            device: "System default".into(),
            rate: 48000,
            channels: 2,
            latency_ms: Some(20.0),
        };
        assert_eq!(
            sound.rows(),
            [
                ("Device", "System default".to_string()),
                ("Rate", "48000 Hz".into()),
                ("Channels", "2".into()),
                ("Latency", "20 ms".into()),
            ]
        );
    }

    #[test]
    fn decoding_leaves_out_what_does_not_apply() {
        let decoding = DecodingStats {
            codec: "h264".into(),
            profile: Some("High".into()),
            fps: Some(30000.0 / 1001.0),
            interlaced: false,
            rotation: 0,
            decoder: "h264".into(),
            runs_on: "CPU".into(),
            why_cpu: None,
        };
        assert_eq!(
            decoding.rows(),
            [
                ("Codec", "h264 High".to_string()),
                ("Frame rate", "29.97 fps".into()),
                ("Decoder", "FFmpeg's h264".into()),
                ("Runs on", "CPU".into()),
            ]
        );
    }
}
