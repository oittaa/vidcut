use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_project::export::{
    AlphaOut, AudioCodec, AudioSettings, Container, EncoderChoice, ExportParams, ExportSettings,
    FirstPass, FlatPass, HdrMode, Multipass, VideoCodec, VideoSettings, validate,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Preset {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Shown in Quick Export.
    #[serde(default)]
    pub quick_export: bool,
    /// Quick Export shows the presets of one family as one item, with a menu
    /// of their sizes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// On a timeline higher than wide, the width and the height of the
    /// preset change places, as Use Vertical Resolution does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turns: bool,
    pub settings: ExportSettings,
}

impl Preset {
    pub fn settings_for(&self, timeline: (u32, u32)) -> ExportSettings {
        turned(self.settings.clone(), self.turns, timeline)
    }
}

pub fn turned(
    mut settings: ExportSettings,
    turns: bool,
    (width, height): (u32, u32),
) -> ExportSettings {
    if turns
        && height > width
        && let Some(v) = settings.video.as_mut()
        && let (Some(w), Some(h)) = (v.width, v.height)
    {
        (v.width, v.height) = (Some(h), Some(w));
    }
    settings
}

fn video(codec: VideoCodec, quality: Option<u32>) -> VideoSettings {
    VideoSettings {
        codec,
        encoder: EncoderChoice::Auto,
        quality,
        bitrate: None,
        speed: None,
        profile: None,
        bit_depth: None,
        width: None,
        height: None,
        hdr: HdrMode::Auto,
        passes: None,
        first_pass: FirstPass::Fast,
        multipass: Multipass::Quarter,
        lookahead: None,
        hdr_metadata: Default::default(),
        mastering_display: None,
        max_cll: None,
        hdr_values: Default::default(),
        manual_hdr: Default::default(),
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

fn audio(codec: AudioCodec, kbps: Option<u64>) -> AudioSettings {
    AudioSettings {
        codec,
        bitrate: kbps.map(|k| k * 1000),
        sample_rate: None,
        tracks: Vec::new(),
        loudness: None,
    }
}

fn preset(
    name: &str,
    title: &str,
    description: &str,
    quick: bool,
    settings: ExportSettings,
) -> Preset {
    Preset {
        name: name.into(),
        title: title.into(),
        description: description.into(),
        quick_export: quick,
        family: None,
        turns: false,
        settings,
    }
}

fn av(container: Container, v: VideoSettings, a: AudioSettings) -> ExportSettings {
    ExportSettings {
        container,
        video: Some(v),
        audio: Some(a),
        declick: true,
        render_speed: None,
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

fn audio_only(container: Container, a: AudioSettings) -> ExportSettings {
    ExportSettings {
        container,
        video: None,
        audio: Some(a),
        declick: true,
        render_speed: None,
    }
}

pub fn builtin_presets() -> Vec<Preset> {
    use AudioCodec as A;
    use Container as C;
    use VideoCodec as V;
    let sized = |w, h, q| VideoSettings {
        width: Some(w),
        height: Some(h),
        ..video(V::H264, Some(q))
    };
    let site = |family: &str, w: u32, h: u32, quick: bool, kbps: Option<u64>| Preset {
        family: Some(family.into()),
        ..preset(
            &format!("{}-{h}p", family.to_lowercase()),
            &format!("{family} {h}p"),
            &format!("MP4, H.264 {w}×{h}, AAC"),
            quick,
            av(C::Mp4, sized(w, h, 18), audio(A::Aac, kbps)),
        )
    };
    let tiktok = |w: u32, h: u32| {
        let mut p = Preset {
            turns: true,
            ..site("TikTok", w, h, false, None)
        };
        if let Some(v) = p.settings.video.as_mut() {
            (v.hdr, v.quality) = (HdrMode::Sdr, Some(20));
        }
        p
    };
    vec![
        preset(
            "av1",
            "AV1",
            "MP4, 10-bit AV1, AAC: small files for YouTube and the web",
            true,
            av(
                C::Mp4,
                VideoSettings {
                    bit_depth: Some(10),
                    ..video(V::Av1, Some(30))
                },
                audio(A::Aac, Some(320)),
            ),
        ),
        preset(
            "h264-master",
            "H.264 Master",
            "QuickTime, high-quality H.264, AAC",
            true,
            av(C::Mov, video(V::H264, Some(16)), audio(A::Aac, None)),
        ),
        preset(
            "h265-master",
            "H.265 Master",
            "QuickTime, 10-bit HEVC (Main10), AAC",
            true,
            av(
                C::Mov,
                VideoSettings {
                    bit_depth: Some(10),
                    ..video(V::Hevc, Some(18))
                },
                audio(A::Aac, None),
            ),
        ),
        preset(
            "prores-422hq",
            "ProRes 422 HQ",
            "QuickTime ProRes 422 HQ, 24-bit PCM: for further editing",
            true,
            av(
                C::Mov,
                VideoSettings {
                    profile: Some("hq".into()),
                    ..video(V::Prores, None)
                },
                audio(A::PcmS24, None),
            ),
        ),
        site("YouTube", 1280, 720, false, Some(320)),
        site("YouTube", 1920, 1080, true, Some(320)),
        site("YouTube", 2560, 1440, false, Some(320)),
        site("YouTube", 3840, 2160, false, Some(320)),
        site("Vimeo", 1280, 720, false, None),
        site("Vimeo", 1920, 1080, true, None),
        site("Vimeo", 3840, 2160, false, None),
        tiktok(1280, 720),
        tiktok(1920, 1080),
        preset(
            "tiktok",
            "TikTok",
            "MP4, H.264 at the timeline size, AAC",
            true,
            av(
                C::Mp4,
                VideoSettings {
                    hdr: HdrMode::Sdr,
                    ..video(V::H264, Some(20))
                },
                audio(A::Aac, None),
            ),
        ),
        preset(
            "vp9-webm",
            "VP9 WebM",
            "WebM, VP9 and Opus: for the web",
            false,
            av(C::Webm, video(V::Vp9, Some(32)), audio(A::Opus, Some(160))),
        ),
        preset(
            "dnxhr-hq",
            "DNxHR HQ",
            "QuickTime DNxHR HQ, 16-bit PCM: for further editing",
            false,
            av(
                C::Mov,
                VideoSettings {
                    profile: Some("hq".into()),
                    ..video(V::Dnxhr, None)
                },
                audio(A::PcmS16, None),
            ),
        ),
        preset(
            "tiff",
            "TIFF",
            "One TIFF file for each frame, RGB 16-bit, no sound",
            false,
            frames(C::Tiff, video(V::Tiff, None)),
        ),
        preset(
            "openexr",
            "OpenEXR",
            "One OpenEXR file for each frame, RGB half, no sound",
            false,
            frames(C::Exr, video(V::Exr, None)),
        ),
        preset(
            "audio-wav",
            "Audio: WAV",
            "24-bit PCM WAV",
            false,
            audio_only(C::Wav, audio(A::PcmS24, None)),
        ),
        preset(
            "audio-flac",
            "Audio: FLAC",
            "Lossless FLAC",
            false,
            audio_only(C::Flac, audio(A::Flac, None)),
        ),
        preset(
            "audio-mp3",
            "Audio: MP3",
            "MP3 320 kb/s",
            false,
            audio_only(C::Mp3, audio(A::Mp3, Some(320))),
        ),
        preset(
            "audio-aac",
            "Audio: AAC",
            "AAC 320 kb/s in M4A",
            false,
            audio_only(C::M4a, audio(A::Aac, Some(320))),
        ),
        preset(
            "audio-opus",
            "Audio: Opus",
            "Opus 160 kb/s in Ogg",
            false,
            audio_only(C::Ogg, audio(A::Opus, Some(160))),
        ),
    ]
}

pub fn usual_preset(params: &ExportParams) -> &'static str {
    match params.per_clip {
        true => "h264-master",
        false => default_preset(&params.output),
    }
}

fn default_preset(output: &Path) -> &'static str {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Container::from_extension)
    {
        Some(Container::Wav) => "audio-wav",
        Some(Container::Flac) => "audio-flac",
        Some(Container::Mp3) => "audio-mp3",
        Some(Container::M4a) => "audio-aac",
        Some(Container::Ogg) => "audio-opus",
        Some(Container::Webm) => "vp9-webm",
        Some(Container::Tiff) => "tiff",
        Some(Container::Exr) => "openexr",
        _ => "h264-master",
    }
}

pub fn parse_toml(text: &str, path: &Path, name_override: Option<&str>) -> Result<Preset> {
    let mut value: toml::Table =
        toml::from_str(text).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let resolved_name = match name_override {
        Some(n) => {
            let trimmed = n.trim();
            if trimmed.is_empty() {
                return Err(Error::usage("a preset needs a name"));
            }
            trimmed.to_string()
        }
        None => match value.get("name") {
            Some(toml::Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(Error::usage("a preset needs a name"));
                }
                trimmed.to_string()
            }
            Some(_) => {
                return Err(Error::usage(format!(
                    "{}: name must be a string",
                    path.display()
                )));
            }
            None => {
                let trimmed = stem.trim();
                if trimmed.is_empty() {
                    return Err(Error::usage("a preset needs a name"));
                }
                trimmed.to_string()
            }
        },
    };
    value.insert("name".into(), toml::Value::String(resolved_name.clone()));
    let title_blank = match value.get("title") {
        None => true,
        Some(toml::Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    if title_blank {
        value.insert("title".into(), toml::Value::String(resolved_name));
    }
    let preset: Preset = toml::Value::Table(value)
        .try_into()
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    validate(&preset.settings)
        .map_err(|e| Error::usage(format!("{}: {}", path.display(), e.message)))?;
    Ok(preset)
}

pub fn format_toml(preset: &Preset) -> Result<String> {
    toml::to_string(preset).map_err(|e| Error::internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size_on(name: &str, timeline: (u32, u32)) -> (Option<u32>, Option<u32>) {
        let p = builtin_presets()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap();
        let v = p.settings_for(timeline).video.unwrap();
        (v.width, v.height)
    }

    #[test]
    fn tiktok_presets_turn_on_a_portrait_timeline() {
        assert_eq!(
            size_on("tiktok-720p", (1080, 1920)),
            (Some(720), Some(1280))
        );
        assert_eq!(
            size_on("tiktok-1080p", (1080, 1920)),
            (Some(1080), Some(1920))
        );
    }

    #[test]
    fn tiktok_presets_keep_their_size_on_a_landscape_or_square_timeline() {
        assert_eq!(
            size_on("tiktok-720p", (1920, 1080)),
            (Some(1280), Some(720))
        );
        assert_eq!(
            size_on("tiktok-1080p", (1080, 1080)),
            (Some(1920), Some(1080))
        );
    }

    #[test]
    fn a_size_of_another_shape_draws_the_timeline_frame_at_its_fit() {
        let drawn = |name: &str, timeline: (u32, u32)| {
            let p = builtin_presets().into_iter().find(|p| p.name == name);
            p.unwrap()
                .settings_for(timeline)
                .video
                .unwrap()
                .drawn_size(timeline)
        };
        assert_eq!(drawn("tiktok-720p", (1080, 1080)), (720, 720));
        assert_eq!(drawn("tiktok-1080p", (1080, 1080)), (1080, 1080));
        assert_eq!(drawn("tiktok-720p", (2560, 1080)), (1280, 540));
        assert_eq!(drawn("tiktok-720p", (1080, 1350)), (720, 900));
        assert_eq!(drawn("tiktok-720p", (3840, 2160)), (1280, 720));
        let custom = VideoSettings {
            width: Some(2001),
            height: Some(1600),
            ..video(VideoCodec::H264, None)
        };
        assert_eq!(custom.drawn_size((1280, 720)), (2016, 1134));
    }

    #[test]
    fn the_quick_tiktok_preset_takes_the_timeline_size() {
        assert_eq!(size_on("tiktok", (1920, 1080)), (None, None));
        assert_eq!(size_on("tiktok", (1080, 1920)), (None, None));
    }

    #[test]
    fn a_preset_without_turns_keeps_its_size_on_a_portrait_timeline() {
        assert_eq!(
            size_on("youtube-1080p", (1080, 1920)),
            (Some(1920), Some(1080))
        );
    }
}
