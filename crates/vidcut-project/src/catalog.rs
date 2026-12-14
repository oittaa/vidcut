use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::speech::{SpeakerModel, SpeechModel};
use crate::transcript::Timing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    pub name: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Hard,
    Cap,
    Soft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    AudioSecs,
    RequestBytes,
    Speakers,
    Channels,
    Terms,
    TermChars,
    GpuGb,
    Scale,
    ChunkFrames,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Doc(&'static str),
    ModelFile,
    Vidcut,
    Unrecorded,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit {
    pub measure: Measure,
    pub value: f64,
    pub kind: Kind,
    pub source: Source,
    pub checked: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service {
    pub url: &'static str,
    pub model: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub dollars_per_hour: f64,
    pub checked: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub times: Option<Timing>,
    pub title: &'static str,
    pub files: &'static [File],
    pub service: Option<Service>,
    pub languages: &'static [&'static str],
    pub limits: &'static [Limit],
    pub price: Option<Price>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Most,
    Least,
    Reached,
}

impl Measure {
    pub const fn direction(self) -> Direction {
        match self {
            Self::GpuGb => Direction::Least,
            Self::Speakers => Direction::Reached,
            _ => Direction::Most,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::AudioSecs => "audio_secs",
            Self::RequestBytes => "request_bytes",
            Self::Speakers => "speakers",
            Self::Channels => "channels",
            Self::Terms => "terms",
            Self::TermChars => "term_chars",
            Self::GpuGb => "gpu_gb",
            Self::Scale => "scale",
            Self::ChunkFrames => "chunk_frames",
        }
    }
}

impl Kind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Hard => "hard",
            Self::Cap => "cap",
            Self::Soft => "soft",
        }
    }
}

impl File {
    pub fn present(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.name)).is_ok_and(|m| m.len() == self.bytes)
    }

    pub fn json(&self, dir: &Path) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "url": self.url,
            "bytes": self.bytes,
            "sha256": self.sha256,
            "present": self.present(dir),
        })
    }
}

impl Limit {
    pub fn json(&self) -> Value {
        let source = match self.source {
            Source::Doc(url) => json!({ "doc": url }),
            Source::ModelFile => json!("model file"),
            Source::Vidcut => json!("vidcut"),
            Source::Unrecorded => json!("not recorded"),
        };
        json!({
            "measure": self.measure.key(),
            "value": self.value,
            "kind": self.kind.key(),
            "source": source,
            "checked": self.checked,
        })
    }
}

impl Model {
    pub fn value(&self, measure: Measure) -> Option<f64> {
        self.limit(measure).map(|l| l.value)
    }

    pub fn limit(&self, measure: Measure) -> Option<Limit> {
        self.limits.iter().find(|l| l.measure == measure).copied()
    }

    pub fn json(&self, dir: &Path) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "times": self.times,
            "files": self.files.iter().map(|f| f.json(dir)).collect::<Vec<_>>(),
            "service": self.service.map(|s| json!({ "url": s.url, "model": s.model })),
            "languages": self.languages,
            "limits": self.limits.iter().map(Limit::json).collect::<Vec<_>>(),
            "price": self.price.map(|p| json!({
                "dollars_per_hour": p.dollars_per_hour,
                "checked": p.checked,
            })),
        })
    }
}

pub fn find(id: &str) -> Option<&'static Model> {
    ALL.iter().copied().find(|m| m.id == id)
}

pub fn ids() -> Vec<&'static str> {
    ALL.iter().map(|m| m.id).collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub languages: Vec<String>,
    pub times: Option<Timing>,
    pub audio_secs: Option<f64>,
    pub speakers: Option<f64>,
}

pub fn differences(model: &Model, found: &Found) -> Vec<String> {
    let mut out = Vec::new();
    if !found.languages.is_empty() && !model.languages.is_empty() {
        let missing: Vec<&str> = found
            .languages
            .iter()
            .filter(|l| !model.languages.iter().any(|k| k.eq_ignore_ascii_case(l)))
            .map(String::as_str)
            .collect();
        let extra: Vec<&str> = model
            .languages
            .iter()
            .filter(|k| !found.languages.iter().any(|l| k.eq_ignore_ascii_case(l)))
            .copied()
            .collect();
        if !missing.is_empty() {
            out.push(format!(
                "languages: the model also knows {}",
                missing.join(", ")
            ));
        }
        if !extra.is_empty() {
            out.push(format!(
                "languages: the model doesn't know {}",
                extra.join(", ")
            ));
        }
    }
    if let (Some(want), Some(have)) = (model.times, found.times)
        && want != have
    {
        out.push(format!(
            "times: the catalog has {}, the model gives {}",
            timing_name(want),
            timing_name(have)
        ));
    }
    for (measure, have) in [
        (Measure::AudioSecs, found.audio_secs),
        (Measure::Speakers, found.speakers),
    ] {
        let Some(have) = have else { continue };
        match model.value(measure) {
            Some(want) if want == have => {}
            Some(want) => out.push(format!(
                "{}: the catalog has {want}, the model reports {have}",
                measure.key()
            )),
            None => out.push(format!(
                "{}: the model reports {have}, the catalog has none",
                measure.key()
            )),
        }
    }
    out
}

fn timing_name(t: Timing) -> &'static str {
    match t {
        Timing::Words => "word times",
        Timing::Phrases => "phrase times",
        Timing::Pauses => "no times",
    }
}

pub fn runtime_json(dir: &Path) -> Value {
    match RUNTIME {
        Some(r) => json!({
            "title": "transcribe.cpp's library",
            "version": TRANSCRIBE_CPP,
            "url": r.url(),
            "bytes": r.bytes,
            "sha256": r.sha256,
            "present": r.present(dir),
        }),
        None => Value::Null,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outside {
    pub model: &'static Model,
    pub limit: Limit,
    pub found: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Verdict {
    pub refusals: Vec<Outside>,
    pub warnings: Vec<Outside>,
}

pub fn check(model: &'static Model, found: &[(Measure, f64)]) -> Verdict {
    let mut verdict = Verdict::default();
    for &(measure, found) in found {
        let Some(limit) = model.limit(measure) else {
            continue;
        };
        let outside = match measure.direction() {
            Direction::Most => found > limit.value,
            Direction::Least => found < limit.value,
            Direction::Reached => found >= limit.value,
        };
        if !outside {
            continue;
        }
        let o = Outside {
            model,
            limit,
            found,
        };
        match limit.kind {
            Kind::Hard => verdict.refusals.push(o),
            Kind::Cap | Kind::Soft => verdict.warnings.push(o),
        }
    }
    verdict
}

const fn limit(measure: Measure, value: f64, kind: Kind, source: Source) -> Limit {
    Limit {
        measure,
        value,
        kind,
        source,
        checked: None,
    }
}

const fn checked(
    measure: Measure,
    value: f64,
    kind: Kind,
    doc: &'static str,
    on: &'static str,
) -> Limit {
    Limit {
        measure,
        value,
        kind,
        source: Source::Doc(doc),
        checked: Some(on),
    }
}

const GEMINI_DOC: &str = "https://ai.google.dev/gemini-api/docs/models/gemini-3.5-transcribe";

const XAI_DOC: &str = "https://docs.x.ai/developers/model-capabilities/audio/speech-to-text";

const NANOVSR_DOC: &str = "https://github.com/filippawlicki/nanovsr";

pub const PARAKEET_ULTRA_GGUF: File = File {
    name: "parakeet-ultra-Q8_0.gguf",
    title: SpeechModel::ParakeetUltra.title(),
    url: "https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b373d0c4ea9/parakeet-ultra-Q8_0.gguf",
    bytes: 740_363_168,
    sha256: "007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59",
};

pub const QWEN3_ASR_GGUF: File = File {
    name: "Qwen3-ASR-1.7B-Q8_0.gguf",
    title: SpeechModel::Qwen3Asr.title(),
    url: "https://huggingface.co/handy-computer/Qwen3-ASR-1.7B-gguf/resolve/0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f/Qwen3-ASR-1.7B-Q8_0.gguf",
    bytes: 2_185_030_624,
    sha256: "9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7",
};

pub const WHISPER_LARGE_V3_GGUF: File = File {
    name: "whisper-large-v3-Q8_0.gguf",
    title: SpeechModel::WhisperLargeV3.title(),
    url: "https://huggingface.co/handy-computer/whisper-large-v3-gguf/resolve/274ad1d1cf680b7ee53cc70f78461394cd3a344b/whisper-large-v3-Q8_0.gguf",
    bytes: 1_668_741_440,
    sha256: "2fa1a5f179f8a511a53e2108db270aa4af3ce08cd976af4180e2854666bb4ba3",
};

pub const SILERO_VAD_GGUF: File = File {
    name: "silero-vad-v6.2-F32.gguf",
    title: "Silero VAD v6.2",
    url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf",
    bytes: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
};

pub const SORTFORMER_GGUF: File = File {
    name: "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    title: "Sortformer speaker detection",
    url: "https://huggingface.co/handy-computer/diar_streaming_sortformer_4spk-v2.1-gguf/resolve/60ebab3ef7cae9869be0abcde13360347e96ba03/diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    bytes: 139_310_336,
    sha256: "a5dacdc650790266c7a362e54e6bf51952015487edaa606c4e11632bc32442a9",
};

pub const MOSS_GGUF: File = File {
    name: "MOSS-Transcribe-Diarize-Q8_0.gguf",
    title: "MOSS speaker detection",
    url: "https://huggingface.co/handy-computer/moss-transcribe-diarize-gguf/resolve/8c603aa6da33a068e39bbd109786f85786a21834/MOSS-Transcribe-Diarize-Q8_0.gguf",
    bytes: 986_900_160,
    sha256: "2f9039f1f06c7795de78f45ec1abea2712e881eb0f5c7ff8a080e66e1a3ce015",
};

pub static PARAKEET_ULTRA: Model = Model {
    id: "parakeet-ultra",
    times: Some(Timing::Words),
    title: SpeechModel::ParakeetUltra.title(),
    files: &[PARAKEET_ULTRA_GGUF],
    service: None,
    languages: &[
        "en", "de", "fr", "es", "it", "pt", "ru", "uk", "hr", "sl", "lv", "lt", "et", "fi", "sv",
        "da", "nl", "pl", "cs", "sk", "hu", "ro", "bg", "el", "mt",
    ],
    limits: &[limit(Measure::GpuGb, 2.0, Kind::Soft, Source::Unrecorded)],
    price: None,
};

pub static QWEN3_ASR: Model = Model {
    id: "qwen3-asr",
    times: Some(Timing::Pauses),
    title: SpeechModel::Qwen3Asr.title(),
    files: &[QWEN3_ASR_GGUF],
    service: None,
    languages: &[
        "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
        "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "ro", "hu", "mk",
    ],
    limits: &[
        limit(Measure::GpuGb, 8.0, Kind::Soft, Source::Unrecorded),
        Limit {
            measure: Measure::AudioSecs,
            value: 5218.56,
            kind: Kind::Hard,
            source: Source::ModelFile,
            checked: Some("2026-10-25"),
        },
    ],
    price: None,
};

pub static WHISPER_LARGE_V3: Model = Model {
    id: "whisper-large-v3",
    times: Some(Timing::Phrases),
    title: SpeechModel::WhisperLargeV3.title(),
    files: &[WHISPER_LARGE_V3_GGUF],
    service: None,
    languages: &[
        "af", "am", "ar", "as", "az", "ba", "be", "bg", "bn", "bo", "br", "bs", "ca", "cs", "cy",
        "da", "de", "el", "en", "es", "et", "eu", "fa", "fi", "fo", "fr", "gl", "gu", "haw", "ha",
        "he", "hi", "hr", "ht", "hu", "hy", "id", "is", "it", "ja", "jw", "ka", "kk", "km", "kn",
        "ko", "la", "lb", "ln", "lo", "lt", "lv", "mg", "mi", "mk", "ml", "mn", "mr", "ms", "mt",
        "my", "ne", "nl", "nn", "no", "oc", "pa", "pl", "ps", "pt", "ro", "ru", "sa", "sd", "si",
        "sk", "sl", "sn", "so", "sq", "sr", "su", "sv", "sw", "ta", "te", "tg", "th", "tk", "tl",
        "tr", "tt", "uk", "ur", "uz", "vi", "yi", "yo", "yue", "zh",
    ],
    limits: &[limit(Measure::GpuGb, 4.0, Kind::Soft, Source::Unrecorded)],
    price: None,
};

pub static SILERO_VAD: Model = Model {
    id: "silero-vad",
    times: None,
    title: "Silero VAD v6.2",
    files: &[SILERO_VAD_GGUF],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub static SORTFORMER: Model = Model {
    id: "sortformer",
    times: None,
    title: "Sortformer speaker detection",
    files: &[SORTFORMER_GGUF],
    service: None,
    languages: &[],
    limits: &[limit(
        Measure::Speakers,
        4.0,
        Kind::Cap,
        Source::Doc("https://huggingface.co/nvidia/diar_streaming_sortformer_4spk-v2.1"),
    )],
    price: None,
};

pub static MOSS: Model = Model {
    id: "moss",
    times: None,
    title: "MOSS speaker detection",
    files: &[MOSS_GGUF],
    service: None,
    languages: &["en", "zh"],
    limits: &[],
    price: None,
};

pub const XAI_LANGUAGES: [&str; 38] = [
    "ar", "bs", "bg", "yue", "ca", "zh", "hr", "cs", "da", "nl", "en", "fil", "fi", "fr", "de",
    "el", "hi", "hu", "id", "it", "ja", "ko", "mk", "ms", "nb", "fa", "pl", "pt", "ro", "ru", "sk",
    "es", "sv", "th", "tr", "uk", "ur", "vi",
];

pub const GOOGLE_LANGUAGES: [&str; 83] = [
    "en-US",
    "es-US",
    "pt-BR",
    "cmn-Hans-CN",
    "yue-Hant-HK",
    "bn-BD",
    "pa-IN",
    "af-ZA",
    "am-ET",
    "ar-EG",
    "hy-AM",
    "as-IN",
    "az-AZ",
    "be-BY",
    "bn-IN",
    "bs-BA",
    "bg-BG",
    "rup-BG",
    "my-MM",
    "ca-ES",
    "ceb",
    "km-KH",
    "hr-HR",
    "cs-CZ",
    "da-DK",
    "nl-NL",
    "en-GB",
    "en-IN",
    "et-EE",
    "fa-IR",
    "fil-PH",
    "fi-FI",
    "fr-FR",
    "gl-ES",
    "ka-GE",
    "de-DE",
    "el-GR",
    "gu-IN",
    "ha-NG",
    "he-IL",
    "hi-IN",
    "hu-HU",
    "is-IS",
    "id-ID",
    "it-IT",
    "ja-JP",
    "jv-ID",
    "kea-CV",
    "kn-IN",
    "kk-KZ",
    "ko-KR",
    "ky-KG",
    "lv-LV",
    "ln-CD",
    "lt-LT",
    "mk-MK",
    "ms-MY",
    "ml-IN",
    "mt-MT",
    "mr-IN",
    "mn-MN",
    "ne-NP",
    "nb-NO",
    "or-IN",
    "pl-PL",
    "pt-PT",
    "pa-Guru-IN",
    "ro-RO",
    "ru-RU",
    "sr-RS",
    "sd-Arab-IN",
    "sk-SK",
    "sl-SI",
    "es-419",
    "sw-KE",
    "sv-SE",
    "tg-TJ",
    "te-IN",
    "th-TH",
    "tr-TR",
    "uk-UA",
    "uz-UZ",
    "vi-VN",
];

pub const XAI_SERVICE: Service = Service {
    url: "https://api.x.ai/v1/stt",
    model: "grok-voice-transcribe-2.0",
};

pub const XAI_REQUEST_BYTES: u64 = 500_000_000;

pub const GOOGLE_SERVICE: Service = Service {
    url: "https://generativelanguage.googleapis.com",
    model: "gemini-3.5-transcribe",
};

pub static XAI: Model = Model {
    id: "xai",
    times: Some(Timing::Words),
    title: SpeechModel::Xai.title(),
    files: &[],
    service: Some(XAI_SERVICE),
    languages: &XAI_LANGUAGES,
    limits: &[
        checked(
            Measure::RequestBytes,
            XAI_REQUEST_BYTES as f64,
            Kind::Hard,
            XAI_DOC,
            "2026-10-25",
        ),
        checked(Measure::Terms, 100.0, Kind::Hard, XAI_DOC, "2026-10-25"),
        checked(Measure::TermChars, 50.0, Kind::Hard, XAI_DOC, "2026-10-25"),
        checked(Measure::Channels, 8.0, Kind::Hard, XAI_DOC, "2026-10-25"),
    ],
    price: Some(Price {
        dollars_per_hour: 0.10,
        checked: "2026-10-25",
    }),
};

pub static GOOGLE: Model = Model {
    id: "google",
    times: Some(Timing::Words),
    title: SpeechModel::Google.title(),
    files: &[],
    service: Some(GOOGLE_SERVICE),
    languages: &GOOGLE_LANGUAGES,
    limits: &[
        checked(
            Measure::AudioSecs,
            1800.0,
            Kind::Hard,
            GEMINI_DOC,
            "2026-10-24",
        ),
        checked(Measure::Speakers, 8.0, Kind::Soft, GEMINI_DOC, "2026-10-24"),
    ],
    price: Some(Price {
        dollars_per_hour: 0.30,
        checked: "2026-10",
    }),
};

pub const DPDFNET_ONNX: File = File {
    name: "onnx/dpdfnet2_48khz_hr.onnx",
    title: "DPDFNet voice isolation",
    url: "https://huggingface.co/Ceva-IP/DPDFNet/resolve/dd6818d00f50c836fed43a6243ebe49116de5964/onnx/dpdfnet2_48khz_hr.onnx",
    bytes: 10_493_337,
    sha256: "7f0575a5cec0ba4ffd8f8bd657e06d007e4ccdd955d76faab922b9d3291dc14b",
};

pub static DPDFNET: Model = Model {
    id: "dpdfnet",
    times: None,
    title: "DPDFNet voice isolation",
    files: &[DPDFNET_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const YUNET_ONNX: File = File {
    name: "yunet/face_detection_yunet_2023mar.onnx",
    title: "YuNet face detection",
    url: "https://huggingface.co/opencv/opencv_zoo/resolve/39a1451d0f9b23fc4ebaed06a277127efa0374d0/models/face_detection_yunet/face_detection_yunet_2023mar.onnx",
    bytes: 232_589,
    sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
};

pub static YUNET: Model = Model {
    id: "yunet",
    times: None,
    title: "YuNet face detection",
    files: &[YUNET_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const RETINAFACE_ONNX: File = File {
    name: "retinaface/retinaface_r34.onnx",
    title: "RetinaFace R34 face detection",
    url: "https://github.com/yakhyo/retinaface-pytorch/releases/download/v0.0.1/retinaface_r34.onnx",
    bytes: 88_502_283,
    sha256: "bd0263dc2a465d32859555cb1741f2d98991eb0053696e8ee33fec583d30e630",
};

pub static RETINAFACE: Model = Model {
    id: "retinaface-r34",
    times: None,
    title: "RetinaFace R34 face detection",
    files: &[RETINAFACE_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const PPOCR_DET_ONNX: File = File {
    name: "ppocr/PP-OCRv5_mobile_det.onnx",
    title: "PP-OCRv5 text detection",
    url: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx",
    bytes: 4_826_518,
    sha256: "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d",
};

pub static PPOCR_DET: Model = Model {
    id: "ppocr-det",
    times: None,
    title: "PP-OCRv5 text detection",
    files: &[PPOCR_DET_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const YOLOX_ONNX: File = File {
    name: "yolox/object_detection_yolox_2022nov.onnx",
    title: "YOLOX-S object detection",
    url: "https://huggingface.co/opencv/object_detection_yolox/resolve/78c368f74ce73ee28fc7a1be418a598c71b58b52/object_detection_yolox_2022nov.onnx",
    bytes: 35_858_002,
    sha256: "c5c2d13e59ae883e6af3b45daea64af4833a4951c92d116ec270d9ddbe998063",
};

pub static YOLOX: Model = Model {
    id: "yolox",
    times: None,
    title: "YOLOX-S object detection",
    files: &[YOLOX_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const VITTRACK_ONNX: File = File {
    name: "vittrack/object_tracking_vittrack_2023sep.onnx",
    title: "VitTrack object tracking",
    url: "https://huggingface.co/opencv/opencv_zoo/resolve/d4938dfc9d4ec5d098bfa33e98b3f3345a236586/models/object_tracking_vittrack/object_tracking_vittrack_2023sep.onnx",
    bytes: 714_726,
    sha256: "2990f0b7cd44d92afa48cd97db6de7be113fc1d9594fddb74e2725c10478e91d",
};

pub static VITTRACK: Model = Model {
    id: "vittrack",
    times: None,
    title: "VitTrack object tracking",
    files: &[VITTRACK_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const UNISAL_WEIGHTS: File = File {
    name: "unisal/weights_best.pth",
    title: "UNISAL saliency",
    url: "https://raw.githubusercontent.com/rdroste/unisal/7f8ca1a7ecb3dbc1bf7fca837cb6186a85ac27d9/training_runs/pretrained_unisal/weights_best.pth",
    bytes: 15_368_928,
    sha256: "4a9157411f1741d588b15670d15295e998805648b8b6348599fe447298338481",
};

pub static UNISAL: Model = Model {
    id: "unisal",
    times: None,
    title: "UNISAL saliency",
    files: &[UNISAL_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const NANOVSR_SCALE: u32 = 4;
pub const NANOVSR_FRAMES: usize = 15;

pub const NANOVSR_WEIGHTS: File = File {
    name: "nanovsr/nanovsr_5.4m.pth",
    title: "NanoVSR 5.4M upscaler",
    url: "https://github.com/filippawlicki/nanovsr/releases/download/v1.0/nanovsr_5.4m.pth",
    bytes: 24_624_333,
    sha256: "42a53e1dc9b928947ea9cea85d7dd6f7bd82b325e92374dc1946d2cbcadf31bc",
};

pub static NANOVSR: Model = Model {
    id: "nanovsr",
    times: None,
    title: "NanoVSR 5.4M",
    files: &[NANOVSR_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[
        checked(
            Measure::Scale,
            NANOVSR_SCALE as f64,
            Kind::Hard,
            NANOVSR_DOC,
            "2026-10-25",
        ),
        limit(
            Measure::ChunkFrames,
            NANOVSR_FRAMES as f64,
            Kind::Hard,
            Source::Vidcut,
        ),
    ],
    price: None,
};

pub const FLASHVSR_SCALE: u32 = 4;

pub const FLASHVSR_FILES: [File; 4] = [
    File {
        name: "flashvsr-plus/turbo/dit.safetensors",
        title: "FlashVSR+ Turbo transformer",
        url: "https://huggingface.co/ruchangyao/FlashVSR_plus/resolve/46b79520946ac67dec94d1566490690953c7debc/turbo/dit.safetensors",
        bytes: 5_676_070_392,
        sha256: "7862b92178176fa3aebc34c6c071daca6b56ab1dddb8e7ff9a01c47f5226ec8b",
    },
    File {
        name: "flashvsr-plus/turbo/lq_proj_in.safetensors",
        title: "FlashVSR+ Turbo input projection",
        url: "https://huggingface.co/ruchangyao/FlashVSR_plus/resolve/46b79520946ac67dec94d1566490690953c7debc/turbo/lq_proj_in.safetensors",
        bytes: 1_151_384_272,
        sha256: "e77b378ae12342eefbb58f924256f362a151b93ce73dd32808fcdaca9c051496",
    },
    File {
        name: "flashvsr-plus/TCDecoder.ckpt",
        title: "FlashVSR+ decoder",
        url: "https://huggingface.co/ruchangyao/FlashVSR_plus/resolve/46b79520946ac67dec94d1566490690953c7debc/TCDecoder.ckpt",
        bytes: 189_018_333,
        sha256: "e224bdcf2f52745cbf4d393ff5374c2ba09e90285d5d19062d2bf63b915b6161",
    },
    File {
        name: "flashvsr-plus/prompt_tensor/posi_prompt.pth",
        title: "FlashVSR+ prompt",
        url: "https://raw.githubusercontent.com/OpenImagingLab/FlashVSR_Plus/b548a2cc2c929d3d4676f2973abe27876ec4dee7/prompt_tensor/posi_prompt.pth",
        bytes: 4_195_504,
        sha256: "4601107a11e4e11a936a6b79df579e54dbc99872132bf542151f0ffd65b4b1ef",
    },
];

pub static FLASHVSR: Model = Model {
    id: "flashvsr",
    times: None,
    title: "FlashVSR+ Turbo",
    files: &FLASHVSR_FILES,
    service: None,
    languages: &[],
    limits: &[limit(
        Measure::Scale,
        FLASHVSR_SCALE as f64,
        Kind::Hard,
        Source::Vidcut,
    )],
    price: None,
};

pub const RIFE_WEIGHTS: File = File {
    name: "rife-4.25/flownet.pkl",
    title: "RIFE 4.25 frame interpolation",
    url: "https://huggingface.co/Upsampler/rife-4-25/resolve/f0fcc3b4c1d3a536baef3b496a235b7128a497c6/flownet.pkl",
    bytes: 24_636_301,
    sha256: "6615790efd627772917205db291f51cd392528a157ecbb2ecaeec3bff8eb6de2",
};

pub static RIFE: Model = Model {
    id: "rife",
    times: None,
    title: "RIFE 4.25",
    files: &[RIFE_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const EMA_VFI_WEIGHTS: File = File {
    name: "ema-vfi/ours_t.pkl",
    title: "EMA-VFI frame interpolation",
    url: "https://huggingface.co/xmanifold/emavfi/resolve/f851d08d1f995fc1bbbdd0cba3752ec80a97529b/ours_t.pkl",
    bytes: 263_760_209,
    sha256: "c09e82d193e303d7b91f1e36bf535886b820cb56105574355211d60a6b557a99",
};

pub static EMA_VFI: Model = Model {
    id: "ema-vfi",
    times: None,
    title: "EMA-VFI",
    files: &[EMA_VFI_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const SAM21_TINY_WEIGHTS: File = File {
    name: "sam2.1/sam2.1_hiera_tiny.pt",
    title: "SAM 2.1 tiny subject mask",
    url: "https://dl.fbaipublicfiles.com/segment_anything_2/092824/sam2.1_hiera_tiny.pt",
    bytes: 156_008_466,
    sha256: "7402e0d864fa82708a20fbd15bc84245c2f26dff0eb43a4b5b93452deb34be69",
};

pub static SAM21_TINY: Model = Model {
    id: "sam2.1-tiny",
    times: None,
    title: "SAM 2.1 tiny",
    files: &[SAM21_TINY_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const SAM21_LARGE_WEIGHTS: File = File {
    name: "sam2.1/sam2.1_hiera_large.pt",
    title: "SAM 2.1 large subject mask",
    url: "https://dl.fbaipublicfiles.com/segment_anything_2/092824/sam2.1_hiera_large.pt",
    bytes: 898_083_611,
    sha256: "2647878d5dfa5098f2f8649825738a9345572bae2d4350a2468587ece47dd318",
};

pub static SAM21_LARGE: Model = Model {
    id: "sam2.1-large",
    times: None,
    title: "SAM 2.1 large",
    files: &[SAM21_LARGE_WEIGHTS],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub const WESPEAKER_ONNX: File = File {
    name: "wespeaker/voxceleb_CAM++_LM.onnx",
    title: "WeSpeaker CAM++ voice signatures",
    url: "https://huggingface.co/Wespeaker/wespeaker-voxceleb-campplus-LM/resolve/c5e01c6fcffcce160861e7e79782828320192b5c/voxceleb_CAM++_LM.onnx",
    bytes: 29_292_449,
    sha256: "1068e4ac3a76bb9c769e6816ef30bf89363f6e966f1d938210cb8ed4038f8e93",
};

pub static WESPEAKER: Model = Model {
    id: "wespeaker",
    times: None,
    title: "WeSpeaker CAM++",
    files: &[WESPEAKER_ONNX],
    service: None,
    languages: &[],
    limits: &[],
    price: None,
};

pub static ALL: [&Model; 22] = [
    &PARAKEET_ULTRA,
    &QWEN3_ASR,
    &WHISPER_LARGE_V3,
    &SILERO_VAD,
    &SORTFORMER,
    &MOSS,
    &WESPEAKER,
    &XAI,
    &GOOGLE,
    &DPDFNET,
    &YUNET,
    &RETINAFACE,
    &PPOCR_DET,
    &YOLOX,
    &VITTRACK,
    &UNISAL,
    &NANOVSR,
    &FLASHVSR,
    &RIFE,
    &EMA_VFI,
    &SAM21_TINY,
    &SAM21_LARGE,
];

pub fn speech(model: SpeechModel) -> &'static Model {
    match model {
        SpeechModel::ParakeetUltra => &PARAKEET_ULTRA,
        SpeechModel::Qwen3Asr => &QWEN3_ASR,
        SpeechModel::WhisperLargeV3 => &WHISPER_LARGE_V3,
        SpeechModel::Xai => &XAI,
        SpeechModel::Google => &GOOGLE,
    }
}

pub fn speakers(model: SpeakerModel) -> Option<&'static Model> {
    match model {
        SpeakerModel::Auto => None,
        SpeakerModel::Moss => Some(&MOSS),
        SpeakerModel::Sortformer => Some(&SORTFORMER),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub title: String,
    pub bytes: Option<u64>,
    pub system: bool,
}

pub fn listed(needs: &[Need]) -> String {
    let names: Vec<String> = needs
        .iter()
        .map(|n| match n.bytes {
            Some(bytes) => format!("{} ({})", n.title, size(bytes)),
            None => format!("{} (size unknown)", n.title),
        })
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1_000_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.0} MB", b as f64 / 1e6),
        b => format!("{:.0} kB", b as f64 / 1e3),
    }
}

pub fn needs(dir: &Path, f: &File) -> Vec<Need> {
    if f.present(dir) {
        return Vec::new();
    }
    vec![Need {
        title: f.title.into(),
        bytes: Some(f.bytes),
        system: false,
    }]
}

pub fn speaker_file(language: Option<&str>, choice: SpeakerModel) -> &'static File {
    match choice {
        SpeakerModel::Moss => &MOSS_GGUF,
        SpeakerModel::Sortformer => &SORTFORMER_GGUF,
        SpeakerModel::Auto if language.is_some_and(|l| MOSS.languages.contains(&l)) => &MOSS_GGUF,
        SpeakerModel::Auto => &SORTFORMER_GGUF,
    }
}

pub fn speakers_by(language: Option<&str>, choice: SpeakerModel) -> Option<&'static File> {
    let unheard = language.is_none() && choice == SpeakerModel::Auto;
    (!unheard).then(|| speaker_file(language, choice))
}

pub fn file_of(model: SpeechModel) -> Option<&'static File> {
    match model {
        SpeechModel::Qwen3Asr => Some(&QWEN3_ASR_GGUF),
        SpeechModel::WhisperLargeV3 => Some(&WHISPER_LARGE_V3_GGUF),
        SpeechModel::ParakeetUltra => Some(&PARAKEET_ULTRA_GGUF),
        SpeechModel::Xai | SpeechModel::Google => None,
    }
}

pub fn holding(f: &File) -> Option<&'static Model> {
    ALL.iter()
        .copied()
        .find(|m| m.files.iter().any(|g| g.name == f.name))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pieces {
    pub untimed_secs: f64,
    pub shortest_secs: f64,
    pub longest_secs: f64,
    pub qwen3_base_mb: f64,
    pub qwen3_mb_per_second: f64,
}

pub const PIECES: Pieces = Pieces {
    untimed_secs: 10.0,
    shortest_secs: 30.0,
    longest_secs: 300.0,
    qwen3_base_mb: 2600.0,
    qwen3_mb_per_second: 6.0,
};

pub const TRANSCRIBE_CPP: &str = "0.5.2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runtime {
    pub lane: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub library: &'static str,
}

impl Runtime {
    pub fn archive(&self) -> String {
        format!("transcribe-native-{TRANSCRIBE_CPP}-{}.tar.gz", self.lane)
    }

    pub fn url(&self) -> String {
        format!(
            "https://github.com/handy-computer/transcribe.cpp/releases/download/v{TRANSCRIBE_CPP}/{}",
            self.archive()
        )
    }

    pub fn home(&self, dir: &Path) -> PathBuf {
        dir.join(format!("transcribe-{TRANSCRIBE_CPP}"))
    }

    pub fn present(&self, dir: &Path) -> bool {
        self.home(dir).join(self.library).is_file()
    }

    pub fn older(&self, dir: &Path) -> Vec<PathBuf> {
        let now = runtime_version(TRANSCRIBE_CPP);
        let older = |name: &str| {
            let v = name.strip_prefix("transcribe-").and_then(runtime_version);
            v.is_some_and(|v| now.as_ref().is_some_and(|now| v < *now))
        };
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .filter(|e| e.file_name().to_str().is_some_and(older))
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect()
    }
}

fn runtime_version(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|n| n.parse().ok()).collect()
}

pub const RUNTIMES: [Runtime; 5] = [
    Runtime {
        lane: "windows-x86_64-cpu-vulkan",
        bytes: 17_825_819,
        sha256: "1a6e671b2cbf12020772583b14aad0ee0b23b8264cd5fec376fee1112eb028ae",
        library: "transcribe.dll",
    },
    Runtime {
        lane: "macos-arm64-metal",
        bytes: 2_619_280,
        sha256: "e61421afccf8fb3d93154e6c84b518b485fb45a06e33038628555d96f8e720f7",
        library: "libtranscribe.dylib",
    },
    Runtime {
        lane: "macos-x86_64-cpu",
        bytes: 1_689_111,
        sha256: "f2aec2d32908ec471ace9fdebc595752117bdb23421837db9d9334263fb976e2",
        library: "libtranscribe.dylib",
    },
    Runtime {
        lane: "linux-x86_64-cpu-vulkan",
        bytes: 22_352_827,
        sha256: "f1180f3f4f533cceb2771931c6c4183f0f4e45443988892c9163dcfe656ac439",
        library: "libtranscribe.so",
    },
    Runtime {
        lane: "linux-aarch64-cpu-vulkan",
        bytes: 18_032_561,
        sha256: "76ed08e7625a3d677e30249714af50be9297c78761bcc5f247a7f11ad03a061f",
        library: "libtranscribe.so",
    },
];

#[cfg(all(windows, target_arch = "x86_64"))]
pub const RUNTIME: Option<Runtime> = Some(RUNTIMES[0]);
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const RUNTIME: Option<Runtime> = Some(RUNTIMES[1]);
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const RUNTIME: Option<Runtime> = Some(RUNTIMES[2]);
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const RUNTIME: Option<Runtime> = Some(RUNTIMES[3]);
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const RUNTIME: Option<Runtime> = Some(RUNTIMES[4]);
#[cfg(not(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
)))]
pub const RUNTIME: Option<Runtime> = None;
