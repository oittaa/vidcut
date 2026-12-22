use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::time::TimeSpec;

crate::patch_struct! {
    default:
    pub struct SpeechParams {
        /// Default: `parakeet-ultra`.
        model: SpeechModel,
        /// A transcribe.cpp GGUF model file to use instead of `model`'s.
        model_file: PathBuf,
        /// A Silero VAD model file (GGUF, or whisper.cpp's `.bin`) to find
        /// the speech with, instead of the one built into vidcut.
        vad_file: PathBuf,
        /// The language spoken, as a code such as `en` or `fi`. Default: the
        /// model tells it from the longest stretch of speech.
        language: String,
        /// How the speech to hear is found: `sound` (the default), everything
        /// louder than `sound_db`; `voice`, the built-in voice-activity
        /// model, which misses singing, speech over music and shouts such as
        /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
        /// were found the same way, at the same `sound_db`; without `find`,
        /// either way does.
        find: FindSpeech,
        /// For `find: sound`: sound quieter than this, in dBFS, for half a
        /// second or more is silence and isn't heard. Default: -40.
        sound_db: f64,
        /// xAI's options, for the `xai` model.
        xai: XaiOptions,
        /// Gemini's options, for the `google` model.
        google: GoogleOptions,
        ;
        /// Download what this computer doesn't have yet: transcribe.cpp's
        /// library, Silero VAD and the model, each checked against its
        /// SHA-256. Without it, a missing one is an error that says what
        /// would be downloaded.
        #[serde(default)]
        download: bool,
        /// Give each word its speaker. On this computer, in English and
        /// Chinese MOSS-Transcribe-Diarize tells them apart, else NVIDIA's
        /// Nemotron 3, in each file; with `xai`, one numbering across every
        /// file heard; with `google`, the same as far as its limit
        /// (`models.list`), past that this computer's. The project names them
        /// (`speakers.set`).
        #[serde(default)]
        speakers: bool,
        /// With `speakers` on this computer, the model that tells them
        /// apart: `moss` (English and Chinese), `nemotron` (any
        /// language, up to 8), or `auto`, by the language (the default).
        #[serde(default)]
        speaker_model: SpeakerModel,
        /// With the `xai` or `google` model: send the audio to that company.
        /// Without it nothing is uploaded, and the error gives the
        /// duration, the size and the estimated cost.
        #[serde(default)]
        send: bool,
    }
}

impl SpeechParams {
    pub fn to_asked(&self) -> crate::transcript::Asked {
        crate::transcript::Asked {
            model: self.model.unwrap_or_default(),
            model_file: self.model_file.clone(),
            vad_file: self.vad_file.clone(),
            language: self.language.clone(),
            download: self.download,
            find: self.find,
            sound_db: self.sound_db,
            speakers: self.speakers,
            speaker_model: self.speaker_model,
            send: self.send,
            xai: self.xai.clone(),
            google: self.google.clone(),
        }
    }
}

/// How the speech to transcribe is found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FindSpeech {
    /// The built-in voice-activity model hears where people speak.
    Voice,
    /// All sound louder than a level: singing and speech over music too.
    #[default]
    Sound,
    /// All of the audio, the silences too.
    None,
}

/// How a subtitle file's times count frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleTimeBase {
    /// `real`, unless the times with fractions of a second fall on timecode
    /// frames and clearly off the frames of real time; round times (whole
    /// seconds, tenths) count for neither. The answer says which, and why
    /// when it is `label`.
    Auto,
    /// Seconds of real time: frame n at n divided by the frame rate (23.976
    /// counts 01:00:00:00 as 01:00:03.600).
    Real,
    /// Timecode read as a clock: whole seconds and frames at the timecode's
    /// rate (01:00:00:00 is 01:00:00.000 at 23.976).
    Label,
}

/// A word from `analyze.words`, sent back to `edit.ripple_delete_words`.
/// The cut uses `start` and `end`; `text` is ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpokenWord {
    #[serde(default)]
    pub text: String,
    pub start: TimeSpec,
    pub end: TimeSpec,
}

/// A speech recognition model: a GGUF file transcribe.cpp runs, or a paid
/// service. `models.list` gives each one's size, languages, limits and
/// price.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SpeechModel {
    /// Parakeet Ultra by Moondream (CC BY 4.0), the default: European
    /// languages, times per word.
    #[default]
    #[serde(rename = "parakeet-ultra")]
    ParakeetUltra,
    /// Qwen3-ASR 1.7B (Apache-2.0). It gives no times until transcribe.cpp
    /// runs its aligner, so its text is spread over the speech in pieces of
    /// 10 s at the most, and its cues' times are estimates.
    #[serde(rename = "qwen3-asr")]
    Qwen3Asr,
    /// Whisper large-v3 (Apache-2.0): times per phrase.
    #[serde(rename = "whisper-large-v3")]
    WhisperLargeV3,
    /// xAI's `grok-voice-transcribe-2.0`, on xAI's servers: times per word.
    /// Everything heard goes in one request. It needs an xAI key and
    /// `send`.
    #[serde(rename = "xai")]
    Xai,
    /// Google's `gemini-3.5-transcribe`, on Google's servers: times per
    /// word, which vidcut always asks for. More speech than its limit is
    /// refused before anything is sent. It needs a Gemini key and `send`.
    #[serde(rename = "google")]
    Google,
}

impl SpeechModel {
    pub const fn id(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "parakeet-ultra",
            Self::Qwen3Asr => "qwen3-asr",
            Self::WhisperLargeV3 => "whisper-large-v3",
            Self::Xai => "xai",
            Self::Google => "google",
        }
    }

    pub fn times_words(self) -> bool {
        crate::catalog::speech(self).times == Some(crate::transcript::Timing::Words)
    }

    pub fn paid(self) -> bool {
        matches!(self, Self::Xai | Self::Google)
    }

    pub fn dollars_per_hour(self) -> f64 {
        crate::catalog::speech(self)
            .price
            .map_or(0.0, |p| p.dollars_per_hour)
    }

    pub fn max_speakers(self) -> Option<u32> {
        crate::catalog::speech(self)
            .value(crate::catalog::Measure::Speakers)
            .map(|n| n as u32)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Parakeet Ultra",
            Self::Qwen3Asr => "Qwen3-ASR 1.7B",
            Self::WhisperLargeV3 => "Whisper large-v3",
            Self::Xai => "xAI Grok Transcribe",
            Self::Google => "Gemini 3.5 Transcribe",
        }
    }

    pub const fn company(self) -> &'static str {
        match self {
            Self::Xai => "xAI",
            Self::Google => "Google",
            _ => "",
        }
    }

    pub fn service(self) -> Option<SpeechService> {
        match self {
            Self::Xai => Some(SpeechService::Xai),
            Self::Google => Some(SpeechService::Google),
            _ => None,
        }
    }
}

/// The model on this computer that tells speakers apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerModel {
    /// MOSS-Transcribe-Diarize in English and Chinese, else Nemotron 3.
    #[default]
    Auto,
    /// MOSS-Transcribe-Diarize: English and Chinese, many speakers.
    Moss,
    /// NVIDIA's Nemotron 3: any language, up to 8 speakers.
    Nemotron,
}

impl SpeakerModel {
    pub fn max_speakers(self) -> Option<u32> {
        crate::catalog::speakers(self)
            .and_then(|m| m.value(crate::catalog::Measure::Speakers))
            .map(|n| n as u32)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Moss => "moss",
            Self::Nemotron => "nemotron",
        }
    }
}

/// A paid speech service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeechService {
    Xai,
    Google,
}

impl SpeechService {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Xai => "xai",
            Self::Google => "google",
        }
    }
}

crate::patch_struct! {
    /// xAI's speech-to-text options, by xAI's own names.
    pub struct XaiOptions {
        /// Default: `grok-voice-transcribe-2.0`.
        model: String,
        /// Keep filler words such as "uh" and "um". Default: true, so Delete
        /// Filler Words finds them.
        filler_words: bool,
        /// xAI's own voice gate, 0 to 1: quieter speech is skipped, and 0
        /// hears everything sent. Default: xAI's, 0.5.
        vad_threshold: f64,
        ;
        /// Names and words to bias the transcript toward: 100 at most, 50
        /// characters each.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keyterm: Vec<String>,
        /// Numbers as digits ("$100" for "one hundred dollars"). It needs
        /// `language`, and works in Arabic, Chinese, English, French, German,
        /// Japanese, Portuguese, Russian, Spanish, Swedish and Vietnamese.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        format: bool,
        /// Each channel on its own. The words are merged by time. With
        /// `speakers`, a word's speaker is its channel. A file with more
        /// channels than xAI allows (`models.list`) is refused.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        multichannel: bool,
    }

    /// Gemini's transcription options, by Google's own names.
    pub struct GoogleOptions {
        /// Default: `gemini-3.5-transcribe`.
        model: String,
        ;
        /// The languages spoken, as BCP-47 codes such as `fi-FI`, for speech
        /// that switches between them. Default: `language`, else Gemini tells.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        language_codes: Vec<String>,
    }
}

/// Where speech is heard from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HearFrom {
    /// Each heard clip's file on its own, as Transcribe Audio hears it, its
    /// words kept with the file and placed through the clip.
    Media,
    /// The mix of the tracks heard.
    Mix,
    /// The words already kept for each heard clip's file, whichever model
    /// made them, placed through the clips; a file without any is
    /// transcribed first, as with `media`.
    Transcript,
}

/// A subtitle file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleFormat {
    /// SubRip (`.srt`).
    Srt,
    /// WebVTT (`.vtt`).
    Vtt,
    /// TTML, written as IMSC1 (`.ttml`).
    Ttml,
}

/// The axes that `picture.reframe` moves the picture on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReframeMode {
    /// Each axis on which the picture is larger than the frame.
    #[default]
    Auto,
    /// Across only.
    Pan,
    /// Up and down only.
    Tilt,
}

impl ReframeMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Pan, Self::Tilt];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Pan => "Pan Only",
            Self::Tilt => "Tilt Only",
        }
    }
}

/// A box on the frame, as fractions of the frame from its top left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReframeBox {
    /// Its middle, `[x, y]`.
    pub center: [f64; 2],
    /// Its width and its height, each above 0 and at most 1.
    pub size: [f64; 2],
}

/// What Ripple Delete Silence counts as silence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detect {
    /// Sound below `threshold_db`.
    #[default]
    Level,
    /// Whatever the speech detector (Silero VAD, on the CPU) doesn't hear as
    /// speech: applause and room noise too.
    Speech,
}
