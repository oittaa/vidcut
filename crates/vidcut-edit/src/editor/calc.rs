use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use crate::EditSettings;
pub(crate) use crate::ops::gallery::{ExportStillImage, WriteStillSidecar};
use crate::ops::markers_pdf::ThumbRgb;
use vidcut_base::error::{Error, Result};
use vidcut_commands::Response;
use vidcut_commands::steps::Step;
use vidcut_project::analysis::{
    BusLoudness, Detections, Follow, Listen, Look, PictureStats, Shake, Shaky, SilenceSettings,
    SoundEnvelope, SoundMatch, SpeechSettings, Tracked, WindowFlow, WindowLook,
};
use vidcut_project::auto_color::AutoResult;
use vidcut_project::cue_text::Encoding;
use vidcut_project::duck::Graph;
use vidcut_project::folder::Folder;
use vidcut_project::imported::{Imported, SubtitleWriting, SubtitleWritten, TimelineFile};
use vidcut_project::lookup;
use vidcut_project::measure::{PlanSpec, SilentTarget};
use vidcut_project::model::{
    Duck, ImageSequence, Kept, Media, MediaDetails, MediaId, MediaInfo, PowerGrades,
    PowerGradesDelta, Project, Retime, SheetId, StillSidecar, Subject, SubtitleFileFormat,
    TimelineSpace, Title, TrackId, Upscaler,
};
use vidcut_project::speech::SubtitleFormat;
use vidcut_project::subtitles::{Read as SubtitlesRead, Timed as SubtitlesTimed};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Asked, Speech};
use vidcut_project::voices::{KnownVoice, Library as VoiceLibrary, Signature, VoiceSample};

use super::ProjectChange;
use super::masks::TrackNeed;
use super::voiceover::{RecordedVoiceover, VoiceoverTake};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbedMedia {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
    pub info: MediaInfo,
    pub sequence: Option<ImageSequence>,
    pub fingerprint: Option<String>,
    pub subtitles: Option<vidcut_project::model::SubtitleFile>,
    pub font: Option<vidcut_project::model::FontFile>,
    pub tags: vidcut_project::model::MediaTags,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedProxy {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub made_with: Option<String>,
    pub copies: Option<vidcut_project::export::Copied>,
}

pub type PresentKey = (PathBuf, u64, i64, Option<ImageSequence>);

pub fn present_key(m: &Media) -> PresentKey {
    (m.path.clone(), m.size, m.mtime_ns, m.sequence.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileWrite {
    Interop {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    BrawSidecar {
        path: PathBuf,
        settings: Box<vidcut_project::camera_raw::BrawSettings>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CopyStill {
    pub from_dir: PathBuf,
    pub to_dir: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoveTranscript {
    pub media: Media,
    pub stream: u32,
    pub key: String,
}

#[derive(Debug, Clone)]
pub struct RenderStillEffect {
    pub project: Box<Project>,
    pub spec: Box<PlanSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportStillEffect {
    pub image: Option<PathBuf>,
    pub lut: Option<PathBuf>,
    pub dest_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaveVoiceEffect {
    pub voice: Option<String>,
    pub name: Option<String>,
    pub color: Option<String>,
    pub sample: VoiceSample,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NeedKey {
    Transcribe(usize, String, String),
    TranscribeFiles(usize, String, String),
    HeardSpeech(usize, Vec<TrackId>, bool),
    VoiceSignatures(usize, MediaId, u32, bool),
    VoiceSpanSignature(usize, MediaId, u32, u64, u64, bool),
    Loudness(usize, String, bool),
    DuckingGraph(usize, SheetId, TrackId, (i64, i64)),
    MeasureDucking(usize, SheetId, TrackId, String, bool),
    SilentParts(usize, SheetId, String, String, String, bool),
    QuietEdges(usize, SheetId, Vec<(i64, i64)>, u64),
    SoundMatch(PresentKey, PresentKey, u8),
    SmartSwitchEnvelope(PresentKey, u32, bool),
    PictureStats(PresentKey),
    AutoBalance(usize, String, bool),
    PickedColors(usize, String, Vec<[u64; 2]>),
    VoiceIsolation(bool),
    AiUpscaler(String, bool),
    Interpolator(String, bool),
    Subjects(PresentKey, String, String, bool),
    Salience(PresentKey, String, bool),
    Tracked(usize, PresentKey, String, bool),
    Shake(usize, Vec<PresentKey>, String),
    LensDistortion(usize, Vec<PresentKey>, String, i64),
    WindowFlow(usize, Vec<PresentKey>, String, String),
    SubjectMasks(usize, String, String, String, bool),
    SubjectTracks(usize, String),
    SaveKnownVoice(
        usize,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        bool,
    ),
    GenerateProxy(usize, MediaId),
    Voiceover(usize),
    Other,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Need {
    Transcribe {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        asked: Asked,
    },
    TranscribeFiles {
        step: usize,
        project: Box<Project>,
        files: Vec<(MediaId, u32, PlanSpec)>,
        asked: Asked,
    },
    HeardSpeech {
        step: usize,
        project: Box<Project>,
        sheet_id: SheetId,
        tracks: Vec<TrackId>,
        download: bool,
    },
    VoiceSignatures {
        step: usize,
        project: Box<Project>,
        media: Box<Media>,
        stream: u32,
        spec: Box<PlanSpec>,
        speech: Arc<Speech>,
        download: bool,
    },
    Probe {
        path: PathBuf,
        rate: Option<Rational>,
    },
    FindFiles {
        dirs: Vec<PathBuf>,
        names: Vec<OsString>,
    },
    ReadFolder {
        path: PathBuf,
    },
    ProbeMany {
        items: Vec<(PathBuf, Option<Rational>)>,
    },
    MediaDetails {
        media: Box<Media>,
    },
    ReadFile {
        path: PathBuf,
    },
    Exists {
        path: PathBuf,
    },
    Present {
        media: Vec<Media>,
    },
    OpenTimeline {
        step: usize,
        path: PathBuf,
        unpack: Option<PathBuf>,
        write: bool,
    },
    ParseOtio {
        text: String,
        base: Option<PathBuf>,
        as_compound_name: Option<String>,
    },
    ParseOtioHoldsProject {
        text: String,
    },
    ParseCompoundStack {
        kept: Kept,
        video: Option<bool>,
        base: Option<PathBuf>,
        fps: Rational,
    },
    CompoundKind {
        kept: Kept,
    },
    ParseEditorTitle {
        kept: Kept,
        height: u32,
    },
    ParseSubtitles {
        bytes: Vec<u8>,
        path: PathBuf,
    },
    FormatSubtitles {
        cues: Vec<SubtitlesTimed>,
        format: SubtitleFormat,
        writing: SubtitleWriting,
    },
    ReadStillSidecar {
        path: PathBuf,
        fps: Rational,
    },
    MarkerThumbs {
        project: Box<Project>,
        sheet_id: SheetId,
        rows: Vec<lookup::index::MarkerRow>,
    },
    RenderStill {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        dry_run: bool,
    },
    ImportStillImage {
        step: usize,
        image: Option<PathBuf>,
        lut: Option<PathBuf>,
        dest_dir: PathBuf,
    },
    Transcripts {
        step: usize,
        media: Box<Media>,
        stream: u32,
    },
    KnownVoices,
    SaveKnownVoice {
        step: usize,
        voice: Option<String>,
        name: Option<String>,
        color: Option<String>,
        sample: VoiceSample,
        model: String,
        dry_run: bool,
    },
    VoiceSpanSignature {
        step: usize,
        project: Box<Project>,
        media: Box<Media>,
        stream: u32,
        spec: Box<PlanSpec>,
        span: (f64, f64),
        download: bool,
    },
    Loudness {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        history: bool,
    },
    DuckingGraph {
        step: usize,
        project: Box<Project>,
        sheet_id: SheetId,
        target: TrackId,
        duck: Duck,
        range: (i64, i64),
    },
    MeasureDucking {
        step: usize,
        project: Box<Project>,
        sheet_id: SheetId,
        target: TrackId,
        duck: Duck,
        download: bool,
    },
    SilentParts {
        step: usize,
        project: Box<Project>,
        sheet_id: SheetId,
        target: SilentTarget,
        settings: SilenceSettings,
        speech: Option<SpeechSettings>,
        download: bool,
    },
    QuietEdges {
        step: usize,
        project: Box<Project>,
        sheet_id: SheetId,
        spans: Vec<(i64, i64)>,
        reach_secs: f64,
    },
    SoundMatch {
        a: Box<Media>,
        b: Box<Media>,
        listen: Listen,
    },
    SmartSwitchEnvelope {
        media: Box<Media>,
        stream: u32,
        better: bool,
    },
    PictureStats {
        media: Box<Media>,
    },
    TimelineColors {
        project: Box<Project>,
        sheet_id: SheetId,
    },
    AutoBalance {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        legacy: bool,
    },
    PickedColors {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        places: Vec<[f64; 2]>,
    },
    ReadBrawSidecar {
        path: PathBuf,
        base: Box<vidcut_project::camera_raw::BrawSettings>,
    },
    VoiceIsolation {
        download: bool,
    },
    AiUpscaler {
        upscaler: Upscaler,
        download: bool,
    },
    Interpolator {
        retime: Retime,
        download: bool,
    },
    Subjects {
        media: Box<Media>,
        subject: Subject,
        look: Look,
        download: bool,
    },
    Salience {
        media: Box<Media>,
        look: Look,
        download: bool,
    },
    Tracked {
        step: usize,
        project: Box<Project>,
        media: Box<Media>,
        spec: Box<PlanSpec>,
        follow: Follow,
        download: bool,
    },
    Shake {
        step: usize,
        project: Box<Project>,
        media: Vec<Media>,
        spec: Box<PlanSpec>,
        look: Shaky,
    },
    LensDistortion {
        step: usize,
        project: Box<Project>,
        media: Vec<Media>,
        spec: Box<PlanSpec>,
        frame: i64,
    },
    WindowFlow {
        step: usize,
        project: Box<Project>,
        media: Vec<Media>,
        spec: Box<PlanSpec>,
        look: WindowLook,
    },
    SubjectMasks {
        step: usize,
        project: Box<Project>,
        spec: Box<PlanSpec>,
        size: vidcut_project::masks::Size,
        subjects: Vec<Vec<vidcut_project::masks::Point>>,
        download: bool,
    },
    SubjectTracks {
        step: usize,
        project: Box<Project>,
        need: Box<TrackNeed>,
    },
    ProxyFile {
        dir: PathBuf,
        file: String,
    },
    IsDir {
        path: PathBuf,
    },
    PowerGrades,
    GenerateProxy {
        step: usize,
        media: Box<Media>,
        longest: u32,
        codec: Option<String>,
        dir: PathBuf,
        dry_run: bool,
    },
    Voiceover(VoiceoverTake),
}

impl Need {
    pub fn key(&self) -> NeedKey {
        match self {
            Self::Transcribe {
                step, spec, asked, ..
            } => NeedKey::Transcribe(*step, format!("{spec:?}"), format!("{asked:?}")),
            Self::TranscribeFiles {
                step, files, asked, ..
            } => NeedKey::TranscribeFiles(*step, format!("{files:?}"), format!("{asked:?}")),
            Self::HeardSpeech {
                step,
                tracks,
                download,
                ..
            } => NeedKey::HeardSpeech(*step, tracks.clone(), *download),
            Self::VoiceSignatures {
                step,
                media,
                stream,
                download,
                ..
            } => NeedKey::VoiceSignatures(*step, media.id, *stream, *download),
            Self::VoiceSpanSignature {
                step,
                media,
                stream,
                span,
                download,
                ..
            } => NeedKey::VoiceSpanSignature(
                *step,
                media.id,
                *stream,
                span.0.to_bits(),
                span.1.to_bits(),
                *download,
            ),
            Self::Loudness {
                step,
                spec,
                history,
                ..
            } => NeedKey::Loudness(*step, format!("{spec:?}"), *history),
            Self::DuckingGraph {
                step,
                sheet_id,
                target,
                range,
                ..
            } => NeedKey::DuckingGraph(*step, *sheet_id, *target, *range),
            Self::MeasureDucking {
                step,
                sheet_id,
                target,
                duck,
                download,
                ..
            } => NeedKey::MeasureDucking(*step, *sheet_id, *target, format!("{duck:?}"), *download),
            Self::SilentParts {
                step,
                sheet_id,
                target,
                settings,
                speech,
                download,
                ..
            } => NeedKey::SilentParts(
                *step,
                *sheet_id,
                format!("{target:?}"),
                format!("{settings:?}"),
                format!("{speech:?}"),
                *download,
            ),
            Self::QuietEdges {
                step,
                sheet_id,
                spans,
                reach_secs,
                ..
            } => NeedKey::QuietEdges(*step, *sheet_id, spans.clone(), reach_secs.to_bits()),
            Self::SoundMatch { a, b, listen } => NeedKey::SoundMatch(
                present_key(a),
                present_key(b),
                match listen {
                    Listen::FirstChannel => 0,
                    Listen::EveryChannel => 1,
                },
            ),
            Self::SmartSwitchEnvelope {
                media,
                stream,
                better,
            } => NeedKey::SmartSwitchEnvelope(present_key(media), *stream, *better),
            Self::PictureStats { media } => NeedKey::PictureStats(present_key(media)),
            Self::AutoBalance {
                step, spec, legacy, ..
            } => NeedKey::AutoBalance(*step, format!("{spec:?}"), *legacy),
            Self::PickedColors {
                step, spec, places, ..
            } => NeedKey::PickedColors(
                *step,
                format!("{spec:?}"),
                places.iter().map(|p| p.map(f64::to_bits)).collect(),
            ),
            Self::VoiceIsolation { download } => NeedKey::VoiceIsolation(*download),
            Self::AiUpscaler { upscaler, download } => {
                NeedKey::AiUpscaler(format!("{upscaler:?}"), *download)
            }
            Self::Interpolator { retime, download } => {
                NeedKey::Interpolator(format!("{retime:?}"), *download)
            }
            Self::Subjects {
                media,
                subject,
                look,
                download,
            } => NeedKey::Subjects(
                present_key(media),
                format!("{subject:?}"),
                format!("{look:?}"),
                *download,
            ),
            Self::Salience {
                media,
                look,
                download,
            } => NeedKey::Salience(present_key(media), format!("{look:?}"), *download),
            Self::Tracked {
                step,
                media,
                spec,
                download,
                ..
            } => NeedKey::Tracked(*step, present_key(media), format!("{spec:?}"), *download),
            Self::Shake {
                step, media, spec, ..
            } => NeedKey::Shake(
                *step,
                media.iter().map(present_key).collect(),
                format!("{spec:?}"),
            ),
            Self::LensDistortion {
                step,
                media,
                spec,
                frame,
                ..
            } => NeedKey::LensDistortion(
                *step,
                media.iter().map(present_key).collect(),
                format!("{spec:?}"),
                *frame,
            ),
            Self::WindowFlow {
                step,
                media,
                spec,
                look,
                ..
            } => NeedKey::WindowFlow(
                *step,
                media.iter().map(present_key).collect(),
                format!("{spec:?}"),
                format!("{look:?}"),
            ),
            Self::SubjectMasks {
                step,
                spec,
                size,
                subjects,
                download,
                ..
            } => NeedKey::SubjectMasks(
                *step,
                format!("{spec:?}"),
                format!("{size:?}"),
                format!("{subjects:?}"),
                *download,
            ),
            Self::SubjectTracks { step, need, .. } => {
                NeedKey::SubjectTracks(*step, format!("{need:?}"))
            }
            Self::SaveKnownVoice {
                step,
                voice,
                name,
                color,
                model,
                dry_run,
                ..
            } => NeedKey::SaveKnownVoice(
                *step,
                voice.clone(),
                name.clone(),
                color.clone(),
                model.clone(),
                *dry_run,
            ),
            Self::GenerateProxy { step, media, .. } => NeedKey::GenerateProxy(*step, media.id),
            Self::Voiceover(take) => NeedKey::Voiceover(take.step),
            _ => NeedKey::Other,
        }
    }

    pub fn is_async(&self) -> bool {
        matches!(
            self,
            Self::Transcribe { .. }
                | Self::TranscribeFiles { .. }
                | Self::HeardSpeech { .. }
                | Self::VoiceSignatures { .. }
                | Self::SaveKnownVoice { .. }
                | Self::VoiceSpanSignature { .. }
                | Self::Loudness { .. }
                | Self::DuckingGraph { .. }
                | Self::MeasureDucking { .. }
                | Self::SilentParts { .. }
                | Self::QuietEdges { .. }
                | Self::SoundMatch { .. }
                | Self::SmartSwitchEnvelope { .. }
                | Self::PictureStats { .. }
                | Self::AutoBalance { .. }
                | Self::PickedColors { .. }
                | Self::VoiceIsolation { .. }
                | Self::AiUpscaler { .. }
                | Self::Interpolator { .. }
                | Self::Subjects { .. }
                | Self::Salience { .. }
                | Self::Tracked { .. }
                | Self::Shake { .. }
                | Self::LensDistortion { .. }
                | Self::WindowFlow { .. }
                | Self::SubjectMasks { .. }
                | Self::SubjectTracks { .. }
                | Self::GenerateProxy { dry_run: false, .. }
                | Self::Voiceover(_)
        )
    }

    pub fn is_job(&self) -> bool {
        match self {
            Self::Transcribe { .. }
            | Self::TranscribeFiles { .. }
            | Self::Subjects { .. }
            | Self::Salience { .. }
            | Self::Tracked { .. }
            | Self::Shake { .. }
            | Self::LensDistortion { .. }
            | Self::WindowFlow { .. }
            | Self::SubjectTracks { .. }
            | Self::GenerateProxy { dry_run: false, .. }
            | Self::Loudness { history: true, .. }
            | Self::Voiceover(_) => true,
            Self::VoiceSignatures { download, .. } => *download,
            _ => false,
        }
    }

    pub fn conflict_message(&self) -> &'static str {
        match self {
            Self::Transcribe { .. } => {
                "the timeline's sound changed while it was being transcribed; run it again"
            }
            Self::TranscribeFiles { .. } => {
                "the files changed while they were being transcribed; run it again"
            }
            Self::HeardSpeech { .. } => {
                "the timeline's sound changed while detecting speech; run it again"
            }
            Self::VoiceSignatures { .. } | Self::VoiceSpanSignature { .. } => {
                "the audio changed while extracting voice signatures; run it again"
            }
            Self::Loudness { .. }
            | Self::DuckingGraph { .. }
            | Self::MeasureDucking { .. }
            | Self::SilentParts { .. }
            | Self::QuietEdges { .. }
            | Self::SoundMatch { .. }
            | Self::SmartSwitchEnvelope { .. } => {
                "the timeline's sound changed while measuring it; run it again"
            }
            Self::PictureStats { .. }
            | Self::AutoBalance { .. }
            | Self::PickedColors { .. }
            | Self::Subjects { .. }
            | Self::Salience { .. }
            | Self::Tracked { .. }
            | Self::Shake { .. }
            | Self::LensDistortion { .. }
            | Self::WindowFlow { .. }
            | Self::SubjectMasks { .. }
            | Self::SubjectTracks { .. } => "the picture changed while analyzing it; run it again",
            Self::VoiceIsolation { .. } | Self::AiUpscaler { .. } | Self::Interpolator { .. } => {
                "the project changed while preparing AI models; run it again"
            }
            Self::GenerateProxy { .. } => {
                "the project changed while generating proxies; run it again"
            }
            _ => "the project changed while reading files; run it again",
        }
    }
}

#[derive(Debug, Clone)]
pub struct KnownTranscript {
    pub step: usize,
    pub spec: PlanSpec,
    pub asked: Asked,
    pub sound_key: String,
    pub speech: Arc<Speech>,
}

#[derive(Debug, Clone)]
pub struct KnownFileTranscripts {
    pub step: usize,
    pub files: Vec<(MediaId, u32, PlanSpec)>,
    pub asked: Asked,
    pub sound_key: String,
    pub speeches: Vec<Arc<Speech>>,
}

#[derive(Debug, Clone)]
pub struct KnownHeardSpeech {
    pub step: usize,
    pub sheet_id: SheetId,
    pub tracks: Vec<TrackId>,
    pub download: bool,
    pub spans: Vec<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct KnownVoiceSignatures {
    pub step: usize,
    pub media: MediaId,
    pub stream: u32,
    pub spec: PlanSpec,
    pub download: bool,
    pub signatures: Result<BTreeMap<u32, Signature>>,
}

type KnownFoundFiles = (Vec<PathBuf>, Vec<OsString>, HashMap<OsString, Vec<PathBuf>>);
type KnownTimeline = (usize, PathBuf, Option<PathBuf>, bool, Result<TimelineFile>);
type KnownParsedOtio = (String, Option<PathBuf>, Option<String>, Result<Imported>);
type KnownCompoundStack = (
    Kept,
    Option<bool>,
    Option<PathBuf>,
    Rational,
    Result<Imported>,
);
type KnownParsedSubtitles = (
    Vec<u8>,
    PathBuf,
    Result<(SubtitlesRead, SubtitleFileFormat, Encoding)>,
);
type KnownImportedStill = (
    usize,
    Option<PathBuf>,
    Option<PathBuf>,
    PathBuf,
    Result<String>,
);
type KnownSavedVoice = (
    usize,
    Option<String>,
    Option<String>,
    Option<String>,
    VoiceSample,
    String,
    bool,
    Result<(KnownVoice, bool, PathBuf)>,
);
type KnownSpanSignature = (
    usize,
    MediaId,
    u32,
    PlanSpec,
    (f64, f64),
    bool,
    Result<Signature>,
);
type KnownDuckingGraph = (usize, SheetId, TrackId, Duck, (i64, i64), Result<Graph>);
type KnownSilentParts = (
    usize,
    SheetId,
    SilentTarget,
    SilenceSettings,
    Option<SpeechSettings>,
    bool,
    Result<Vec<(i64, i64)>>,
);
type KnownQuietEdges = (
    usize,
    SheetId,
    Vec<(i64, i64)>,
    f64,
    Result<Vec<(i64, i64)>>,
);
type KnownSoundMatch = (PresentKey, PresentKey, Listen, Result<Option<SoundMatch>>);
type KnownEnvelope = (PresentKey, u32, bool, Result<Arc<SoundEnvelope>>);
type KnownSubject = (PresentKey, Subject, Look, bool, Result<Arc<Detections>>);
type KnownSalience = (PresentKey, Look, bool, Result<Arc<Detections>>);
type KnownTracked = (
    usize,
    PresentKey,
    PlanSpec,
    Follow,
    bool,
    Result<Arc<Tracked>>,
);
type KnownShake = (usize, Vec<PresentKey>, PlanSpec, Shaky, Result<Arc<Shake>>);
type KnownWindowFlow = (
    usize,
    Vec<PresentKey>,
    PlanSpec,
    WindowLook,
    Result<Arc<WindowFlow>>,
);
type KnownSubjectMasks = (
    usize,
    PlanSpec,
    vidcut_project::masks::Size,
    Vec<Vec<vidcut_project::masks::Point>>,
    bool,
    Result<Vec<Arc<[f32]>>>,
);
type KnownPickedColors = (usize, PlanSpec, Vec<[f64; 2]>, Result<Vec<[f64; 3]>>);
type KnownLensDistortion = (usize, Vec<PresentKey>, PlanSpec, i64, Result<f64>);
type KnownSubjectTracks = (usize, TrackNeed, Result<Vec<String>>);
type KnownGeneratedProxy = (
    (
        usize,
        MediaId,
        PresentKey,
        vidcut_project::model::ColorSpace,
    ),
    (u32, Option<String>, PathBuf, bool),
    Result<GeneratedProxy>,
);

type KnownTimelineColors = (
    SheetId,
    vidcut_project::model::TimelineColors,
    Vec<(MediaId, vidcut_project::model::ColorSpace)>,
    TimelineSpace,
);

pub(super) type MaskHasFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;
pub(super) type MaskGetFn = Arc<dyn Fn(&str) -> Option<Arc<[f32]>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct MaskLookup {
    pub has: Option<MaskHasFn>,
    pub get: Option<MaskGetFn>,
}

impl std::fmt::Debug for MaskLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaskLookup").finish_non_exhaustive()
    }
}

impl MaskLookup {
    pub fn has(&self, name: &str) -> bool {
        self.has.as_ref().is_some_and(|f| f(name))
    }

    pub fn get(&self, name: &str) -> Option<Arc<[f32]>> {
        self.get.as_ref()?(name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct KnownValues {
    pub masks: MaskLookup,
    pub transcripts: Vec<KnownTranscript>,
    pub file_transcripts: Vec<KnownFileTranscripts>,
    pub heard_speech: Vec<KnownHeardSpeech>,
    pub voice_signatures: Vec<KnownVoiceSignatures>,
    pub probes: HashMap<(PathBuf, Option<Rational>), Result<ProbedMedia>>,
    pub found_files: Vec<KnownFoundFiles>,
    pub folders: HashMap<PathBuf, Result<Folder>>,
    pub media_details: HashMap<PresentKey, Result<MediaDetails>>,
    pub files: HashMap<PathBuf, Result<Vec<u8>>>,
    pub braw_sidecars: HashMap<PathBuf, Result<vidcut_project::camera_raw::BrawSettings>>,
    pub exists: HashMap<PathBuf, bool>,
    pub present: HashMap<PresentKey, bool>,
    pub timelines: Vec<KnownTimeline>,
    pub parsed_otio: Vec<KnownParsedOtio>,
    pub otio_holds_project: HashMap<String, bool>,
    pub compound_stacks: Vec<KnownCompoundStack>,
    pub compound_kinds: HashMap<Kept, String>,
    pub editor_titles: Vec<(Kept, u32, Option<Title>)>,
    pub parsed_subtitles: Vec<KnownParsedSubtitles>,
    pub formatted_subtitles: Vec<(
        Vec<SubtitlesTimed>,
        SubtitleFormat,
        SubtitleWriting,
        SubtitleWritten,
    )>,
    pub sidecars: Vec<(PathBuf, Rational, Result<StillSidecar>)>,
    pub marker_thumbs: Vec<(
        SheetId,
        Vec<lookup::index::MarkerRow>,
        Vec<Option<ThumbRgb>>,
    )>,
    pub rendered_stills: Vec<(usize, PlanSpec, bool, Result<String>)>,
    pub imported_stills: Vec<KnownImportedStill>,
    pub kept_transcripts: Vec<(
        usize,
        PresentKey,
        u32,
        Result<Vec<crate::transcripts::Kept>>,
    )>,
    pub known_voices: Option<Result<VoiceLibrary>>,
    pub saved_voices: Vec<KnownSavedVoice>,
    pub voice_span_signatures: Vec<KnownSpanSignature>,
    pub loudness: Vec<(usize, PlanSpec, bool, Result<Vec<BusLoudness>>)>,
    pub ducking_graphs: Vec<KnownDuckingGraph>,
    pub measured_ducking: Vec<(usize, SheetId, TrackId, Duck, bool, Result<()>)>,
    pub silent_parts: Vec<KnownSilentParts>,
    pub quiet_edges: Vec<KnownQuietEdges>,
    pub sound_matches: Vec<KnownSoundMatch>,
    pub smart_switch_envelopes: Vec<KnownEnvelope>,
    pub picture_stats: Vec<(PresentKey, Result<Arc<PictureStats>>)>,
    pub timeline_colors: Vec<KnownTimelineColors>,
    pub auto_balances: Vec<(usize, PlanSpec, bool, Result<AutoResult>)>,
    pub picked_colors: Vec<KnownPickedColors>,
    pub voice_isolation: Vec<(bool, Result<()>)>,
    pub ai_upscalers: Vec<(Upscaler, bool, Result<()>)>,
    pub interpolators: Vec<(Retime, bool, Result<()>)>,
    pub subjects: Vec<KnownSubject>,
    pub salience: Vec<KnownSalience>,
    pub tracked: Vec<KnownTracked>,
    pub shakes: Vec<KnownShake>,
    pub lens_distortions: Vec<KnownLensDistortion>,
    pub window_flows: Vec<KnownWindowFlow>,
    pub subject_masks: Vec<KnownSubjectMasks>,
    pub subject_tracks: Vec<KnownSubjectTracks>,
    pub proxy_files: HashMap<(PathBuf, String), (PathBuf, bool)>,
    pub is_dir: HashMap<PathBuf, bool>,
    pub powergrades: Option<Result<PowerGrades>>,
    pub generated_proxies: Vec<KnownGeneratedProxy>,
    pub voiceovers: Vec<(usize, Result<RecordedVoiceover>)>,
}

impl KnownValues {
    pub fn voiceover(&self, step: usize) -> Option<&Result<RecordedVoiceover>> {
        self.voiceovers
            .iter()
            .find(|(of, _)| *of == step)
            .map(|(_, r)| r)
    }

    pub fn transcript(
        &self,
        step: usize,
        spec: &PlanSpec,
        asked: &Asked,
    ) -> Option<&KnownTranscript> {
        self.transcripts
            .iter()
            .find(|t| t.step == step && t.spec == *spec && t.asked == *asked)
    }

    pub fn file_transcripts(
        &self,
        step: usize,
        files: &[(MediaId, u32, PlanSpec)],
        asked: &Asked,
    ) -> Option<&KnownFileTranscripts> {
        self.file_transcripts
            .iter()
            .find(|t| t.step == step && t.files == files && t.asked == *asked)
    }

    pub fn heard_speech(
        &self,
        step: usize,
        sheet_id: &SheetId,
        tracks: &[TrackId],
        download: bool,
    ) -> Option<&[(f64, f64)]> {
        self.heard_speech
            .iter()
            .find(|h| {
                h.step == step
                    && h.sheet_id == *sheet_id
                    && h.tracks == tracks
                    && h.download == download
            })
            .map(|h| h.spans.as_slice())
    }

    pub fn voice_signatures(
        &self,
        step: usize,
        media: MediaId,
        stream: u32,
        spec: &PlanSpec,
        download: bool,
    ) -> Option<&Result<BTreeMap<u32, Signature>>> {
        self.voice_signatures
            .iter()
            .find(|v| {
                v.step == step
                    && v.media == media
                    && v.stream == stream
                    && v.spec == *spec
                    && v.download == download
            })
            .map(|v| &v.signatures)
    }
}

#[derive(Debug, Clone)]
pub enum UsedTranscript {
    Mix {
        project: Box<Project>,
        spec: Box<PlanSpec>,
        asked: Asked,
        sound_key: String,
    },
    Files {
        step: usize,
        project: Box<Project>,
        files: Vec<(MediaId, u32, PlanSpec)>,
        asked: Asked,
        sound_key: String,
    },
}

#[derive(Debug, Default)]
pub struct EditEffects {
    pub used_transcripts: Vec<UsedTranscript>,
    pub pg: Option<PowerGradesDelta>,
    pub file_writes: Vec<FileWrite>,
    pub render_stills: Vec<RenderStillEffect>,
    pub import_stills: Vec<ImportStillEffect>,
    pub copy_stills: Vec<CopyStill>,
    pub export_stills: Vec<ExportStillImage>,
    pub write_sidecars: Vec<WriteStillSidecar>,
    pub remove_transcripts: Vec<RemoveTranscript>,
    pub mask_puts: Vec<(String, Arc<[f32]>)>,
    pub remove_proxies: Vec<(PathBuf, String)>,
    pub save_voices: Vec<SaveVoiceEffect>,
}

#[derive(Debug)]
pub struct EditOutput {
    pub base_rev: u64,
    pub project: Arc<Project>,
    pub response: Response,
    pub step: Option<Step>,
    pub effects: EditEffects,
    pub diff: vidcut_commands::project_diff::ProjectDiff,
    pub(crate) change: Option<ProjectChange>,
    pub dry_run: bool,
    pub(crate) no_op: bool,
}

impl EditOutput {
    pub fn commits(&self) -> bool {
        !self.dry_run && !self.no_op && self.step.is_some()
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum EditOutcome {
    Done(Box<EditOutput>),
    Need(Need),
}

pub enum Missing {
    Need(Box<Need>),
    Err(Error),
}

impl From<Error> for Missing {
    fn from(e: Error) -> Self {
        Self::Err(e)
    }
}

impl From<vidcut_project::time::TimeError> for Missing {
    fn from(e: vidcut_project::time::TimeError) -> Self {
        Self::Err(Error::from(e))
    }
}

pub type Ask<T> = std::result::Result<T, Missing>;

pub struct CalcCtx<'a> {
    pub settings: &'a EditSettings,
    pub known: &'a KnownValues,
    pub used: &'a mut Vec<UsedTranscript>,
    pub file_writes: &'a mut Vec<FileWrite>,
    pub render_stills: &'a mut Vec<RenderStillEffect>,
    pub import_stills: &'a mut Vec<ImportStillEffect>,
    pub copy_stills: &'a mut Vec<CopyStill>,
    pub export_stills: &'a mut Vec<ExportStillImage>,
    pub write_sidecars: &'a mut Vec<WriteStillSidecar>,
    pub remove_transcripts: &'a mut Vec<RemoveTranscript>,
    pub mask_puts: &'a mut Vec<(String, Arc<[f32]>)>,
    pub remove_proxies: &'a mut Vec<(PathBuf, String)>,
    pub save_voices: &'a mut Vec<SaveVoiceEffect>,
    pub now_ms: u64,
    pub step: usize,
}

impl CalcCtx<'_> {
    pub fn transcribe(&mut self, p: &Project, spec: &PlanSpec, asked: &Asked) -> Ask<Arc<Speech>> {
        if let Some(found) = self.known.transcript(self.step, spec, asked) {
            self.used.push(UsedTranscript::Mix {
                project: Box::new(p.clone()),
                spec: Box::new(spec.clone()),
                asked: asked.clone(),
                sound_key: found.sound_key.clone(),
            });
            return Ok(found.speech.clone());
        }
        Err(Missing::Need(Box::new(Need::Transcribe {
            step: self.step,
            project: Box::new(p.clone()),
            spec: Box::new(spec.clone()),
            asked: asked.clone(),
        })))
    }

    pub fn transcribe_files(
        &mut self,
        p: &Project,
        files: &[(&Media, u32, PlanSpec)],
        asked: &Asked,
    ) -> Ask<Vec<Arc<Speech>>> {
        let owned: Vec<(MediaId, u32, PlanSpec)> = files
            .iter()
            .map(|(m, s, spec)| (m.id, *s, spec.clone()))
            .collect();
        if let Some(found) = self.known.file_transcripts(self.step, &owned, asked) {
            self.used.push(UsedTranscript::Files {
                step: self.step,
                project: Box::new(p.clone()),
                files: owned,
                asked: asked.clone(),
                sound_key: found.sound_key.clone(),
            });
            return Ok(found.speeches.clone());
        }
        Err(Missing::Need(Box::new(Need::TranscribeFiles {
            step: self.step,
            project: Box::new(p.clone()),
            files: owned,
            asked: asked.clone(),
        })))
    }

    pub fn heard_speech(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        tracks: &[TrackId],
        download: bool,
    ) -> Ask<Vec<(f64, f64)>> {
        if let Some(found) = self
            .known
            .heard_speech(self.step, sheet_id, tracks, download)
        {
            return Ok(found.to_vec());
        }
        Err(Missing::Need(Box::new(Need::HeardSpeech {
            step: self.step,
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
            tracks: tracks.to_vec(),
            download,
        })))
    }

    pub fn voice_signatures(
        &self,
        p: &Project,
        media: &Media,
        stream: u32,
        spec: &PlanSpec,
        speech: &Arc<Speech>,
        download: bool,
    ) -> Ask<Result<BTreeMap<u32, Signature>>> {
        if let Some(found) = self
            .known
            .voice_signatures(self.step, media.id, stream, spec, download)
        {
            return Ok(found.clone());
        }
        Err(Missing::Need(Box::new(Need::VoiceSignatures {
            step: self.step,
            project: Box::new(p.clone()),
            media: Box::new(media.clone()),
            stream,
            spec: Box::new(spec.clone()),
            speech: speech.clone(),
            download,
        })))
    }

    pub fn probe(&self, path: &Path, rate: Option<Rational>) -> Ask<Result<ProbedMedia>> {
        let key = (path.to_path_buf(), rate);
        if let Some(r) = self.known.probes.get(&key) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Probe { path: key.0, rate })))
    }

    pub(crate) fn probe_all(&self, items: &[(PathBuf, Option<Rational>)]) -> Ask<()> {
        let missing: Vec<(PathBuf, Option<Rational>)> = items
            .iter()
            .filter(|k| !self.known.probes.contains_key(*k))
            .cloned()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Missing::Need(Box::new(Need::ProbeMany { items: missing })))
    }

    pub fn find_files(
        &self,
        dirs: &[PathBuf],
        names: &HashSet<OsString>,
    ) -> Ask<HashMap<OsString, Vec<PathBuf>>> {
        let mut sorted: Vec<OsString> = names.iter().cloned().collect();
        sorted.sort();
        if let Some((_, _, found)) = self
            .known
            .found_files
            .iter()
            .find(|(d, n, _)| d.as_slice() == dirs && *n == sorted)
        {
            return Ok(found.clone());
        }
        Err(Missing::Need(Box::new(Need::FindFiles {
            dirs: dirs.to_vec(),
            names: sorted,
        })))
    }

    pub(crate) fn find_file(&self, dirs: &[PathBuf], name: &OsStr) -> Ask<Vec<PathBuf>> {
        let names = HashSet::from([name.to_os_string()]);
        Ok(self
            .find_files(dirs, &names)?
            .remove(name)
            .unwrap_or_default())
    }

    pub fn read_folder(&self, path: &Path) -> Ask<Result<Folder>> {
        if let Some(r) = self.known.folders.get(path) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ReadFolder {
            path: path.to_path_buf(),
        })))
    }

    pub fn media_details(&self, m: &Media) -> Ask<Result<MediaDetails>> {
        let key = present_key(m);
        if let Some(r) = self.known.media_details.get(&key) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::MediaDetails {
            media: Box::new(m.clone()),
        })))
    }

    pub fn read_file(&self, path: &Path) -> Ask<Result<Vec<u8>>> {
        if let Some(r) = self.known.files.get(path) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ReadFile {
            path: path.to_path_buf(),
        })))
    }

    pub fn read_braw_sidecar(
        &self,
        path: &Path,
        base: &vidcut_project::camera_raw::BrawSettings,
    ) -> Ask<Result<vidcut_project::camera_raw::BrawSettings>> {
        if let Some(r) = self.known.braw_sidecars.get(path) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ReadBrawSidecar {
            path: path.to_path_buf(),
            base: Box::new(base.clone()),
        })))
    }

    pub fn exists(&self, path: &Path) -> Ask<bool> {
        if let Some(&ok) = self.known.exists.get(path) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::Exists {
            path: path.to_path_buf(),
        })))
    }

    pub(crate) fn present_all<'a>(&self, media: impl IntoIterator<Item = &'a Media>) -> Ask<()> {
        let missing: Vec<Media> = media
            .into_iter()
            .filter(|m| !self.known.present.contains_key(&present_key(m)))
            .cloned()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Missing::Need(Box::new(Need::Present { media: missing })))
    }

    pub fn is_present(&self, m: &Media) -> Ask<bool> {
        if let Some(&ok) = self.known.present.get(&present_key(m)) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::Present {
            media: vec![m.clone()],
        })))
    }

    pub fn open_timeline(
        &self,
        path: &Path,
        unpack: Option<&Path>,
        write: bool,
    ) -> Ask<Result<TimelineFile>> {
        if let Some((_, _, _, _, r)) = self.known.timelines.iter().find(|(s, p, u, w, _)| {
            *s == self.step && p == path && u.as_deref() == unpack && *w == write
        }) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::OpenTimeline {
            step: self.step,
            path: path.to_path_buf(),
            unpack: unpack.map(Path::to_path_buf),
            write,
        })))
    }

    pub(crate) fn parse_otio(
        &self,
        text: &str,
        base: Option<&Path>,
        as_compound_name: Option<&str>,
    ) -> Ask<Result<Imported>> {
        if let Some((_, _, _, r)) = self.known.parsed_otio.iter().find(|(t, b, n, _)| {
            t == text && b.as_deref() == base && n.as_deref() == as_compound_name
        }) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ParseOtio {
            text: text.to_string(),
            base: base.map(Path::to_path_buf),
            as_compound_name: as_compound_name.map(str::to_string),
        })))
    }

    pub(crate) fn parse_otio_holds_project(&self, text: &str) -> Ask<bool> {
        if let Some(&ok) = self.known.otio_holds_project.get(text) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::ParseOtioHoldsProject {
            text: text.to_string(),
        })))
    }

    pub(crate) fn parse_compound_stack(
        &self,
        kept: &Kept,
        video: Option<bool>,
        base: Option<&Path>,
        fps: Rational,
    ) -> Ask<Result<Imported>> {
        if let Some((_, _, _, _, r)) =
            self.known.compound_stacks.iter().find(|(k, v, b, f, _)| {
                k == kept && *v == video && b.as_deref() == base && *f == fps
            })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ParseCompoundStack {
            kept: kept.clone(),
            video,
            base: base.map(Path::to_path_buf),
            fps,
        })))
    }

    pub fn compound_kind(&self, kept: &Kept) -> Ask<String> {
        if let Some(s) = self.known.compound_kinds.get(kept) {
            return Ok(s.clone());
        }
        Err(Missing::Need(Box::new(Need::CompoundKind {
            kept: kept.clone(),
        })))
    }

    pub(crate) fn parse_editor_title(&self, kept: &Kept, height: u32) -> Ask<Option<Title>> {
        if let Some((_, _, t)) = self
            .known
            .editor_titles
            .iter()
            .find(|(k, h, _)| k == kept && *h == height)
        {
            return Ok(t.clone());
        }
        Err(Missing::Need(Box::new(Need::ParseEditorTitle {
            kept: kept.clone(),
            height,
        })))
    }

    pub(crate) fn parse_subtitles(
        &self,
        bytes: &[u8],
        path: &Path,
    ) -> Ask<Result<(SubtitlesRead, SubtitleFileFormat, Encoding)>> {
        if let Some((_, _, r)) = self
            .known
            .parsed_subtitles
            .iter()
            .find(|(b, p, _)| b.as_slice() == bytes && p == path)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ParseSubtitles {
            bytes: bytes.to_vec(),
            path: path.to_path_buf(),
        })))
    }

    pub(crate) fn format_subtitles(
        &self,
        cues: &[SubtitlesTimed],
        format: SubtitleFormat,
        writing: &SubtitleWriting,
    ) -> Ask<SubtitleWritten> {
        if let Some((_, _, _, w)) = self
            .known
            .formatted_subtitles
            .iter()
            .find(|(c, f, wr, _)| c.as_slice() == cues && *f == format && wr == writing)
        {
            return Ok(w.clone());
        }
        Err(Missing::Need(Box::new(Need::FormatSubtitles {
            cues: cues.to_vec(),
            format,
            writing: writing.clone(),
        })))
    }

    pub fn read_still_sidecar(&self, path: &Path, fps: Rational) -> Ask<Result<StillSidecar>> {
        if let Some((_, _, r)) = self
            .known
            .sidecars
            .iter()
            .find(|(p, f, _)| p == path && *f == fps)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ReadStillSidecar {
            path: path.to_path_buf(),
            fps,
        })))
    }

    pub fn marker_thumbs(
        &self,
        project: &Project,
        sheet_id: &SheetId,
        rows: &[lookup::index::MarkerRow],
    ) -> Ask<Vec<Option<ThumbRgb>>> {
        if let Some((_, _, thumbs)) = self
            .known
            .marker_thumbs
            .iter()
            .find(|(s, r, _)| s == sheet_id && r.as_slice() == rows)
        {
            return Ok(thumbs.clone());
        }
        Err(Missing::Need(Box::new(Need::MarkerThumbs {
            project: Box::new(project.clone()),
            sheet_id: *sheet_id,
            rows: rows.to_vec(),
        })))
    }

    pub fn still(&self, project: &Project, spec: &PlanSpec, dry_run: bool) -> Ask<Result<String>> {
        if let Some((_, _, _, r)) = self
            .known
            .rendered_stills
            .iter()
            .find(|(s, sp, d, _)| *s == self.step && sp == spec && *d == dry_run)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::RenderStill {
            step: self.step,
            project: Box::new(project.clone()),
            spec: Box::new(spec.clone()),
            dry_run,
        })))
    }

    pub fn import_still_image(
        &self,
        image: Option<&Path>,
        lut: Option<&Path>,
        dest_dir: &Path,
    ) -> Ask<Result<String>> {
        if let Some((_, _, _, _, r)) = self.known.imported_stills.iter().find(|(s, i, l, d, _)| {
            *s == self.step && i.as_deref() == image && l.as_deref() == lut && d == dest_dir
        }) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::ImportStillImage {
            step: self.step,
            image: image.map(Path::to_path_buf),
            lut: lut.map(Path::to_path_buf),
            dest_dir: dest_dir.to_path_buf(),
        })))
    }

    pub(crate) fn write_interop_file(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.file_writes.push(FileWrite::Interop { path, bytes });
    }

    pub fn write_braw_sidecar(
        &mut self,
        path: PathBuf,
        settings: vidcut_project::camera_raw::BrawSettings,
    ) {
        self.file_writes.push(FileWrite::BrawSidecar {
            path,
            settings: Box::new(settings),
        });
    }

    pub fn copy_still(&mut self, from_dir: &Path, to_dir: &Path, name: &str) {
        self.copy_stills.push(CopyStill {
            from_dir: from_dir.to_path_buf(),
            to_dir: to_dir.to_path_buf(),
            name: name.to_string(),
        });
    }

    pub fn remove_transcript(&mut self, media: &Media, stream: u32, key: &str) {
        self.remove_transcripts.push(RemoveTranscript {
            media: media.clone(),
            stream,
            key: key.to_string(),
        });
    }

    pub fn transcripts(
        &self,
        media: &Media,
        stream: u32,
    ) -> Ask<Result<Vec<crate::transcripts::Kept>>> {
        let key = present_key(media);
        if let Some((_, _, _, r)) = self
            .known
            .kept_transcripts
            .iter()
            .find(|(st, k, s, _)| *st == self.step && *k == key && *s == stream)
        {
            return Ok(r.clone().map(|kept| {
                kept.into_iter()
                    .filter(|k| {
                        !self.remove_transcripts.iter().any(|rem| {
                            rem.stream == stream
                                && rem.media.id == media.id
                                && rem.key == crate::transcripts::key(&k.speech)
                        })
                    })
                    .collect()
            }));
        }
        Err(Missing::Need(Box::new(Need::Transcripts {
            step: self.step,
            media: Box::new(media.clone()),
            stream,
        })))
    }

    pub fn known_voices(&self) -> Ask<Result<VoiceLibrary>> {
        if let Some(r) = &self.known.known_voices {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::KnownVoices)))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_known_voice(
        &mut self,
        voice: Option<&str>,
        name: Option<&str>,
        color: Option<String>,
        sample: VoiceSample,
        model: &str,
        dry_run: bool,
    ) -> Ask<Result<(KnownVoice, bool, PathBuf)>> {
        if let Some((_, _, _, _, _, _, _, r)) =
            self.known
                .saved_voices
                .iter()
                .find(|(st, v, n, c, s, m, d, _)| {
                    *st == self.step
                        && v.as_deref() == voice
                        && n.as_deref() == name
                        && *c == color
                        && *s == sample
                        && m == model
                        && *d == dry_run
                })
        {
            if !dry_run && r.is_ok() {
                self.save_voices.push(SaveVoiceEffect {
                    voice: voice.map(str::to_string),
                    name: name.map(str::to_string),
                    color,
                    sample,
                    model: model.to_string(),
                });
            }
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SaveKnownVoice {
            step: self.step,
            voice: voice.map(str::to_string),
            name: name.map(str::to_string),
            color,
            sample,
            model: model.to_string(),
            dry_run,
        })))
    }

    pub fn voice_span_signature(
        &self,
        p: &Project,
        (media, stream): (&Media, u32),
        spec: &PlanSpec,
        span: (f64, f64),
        download: bool,
    ) -> Ask<Result<Signature>> {
        if let Some((_, _, _, _, _, _, r)) =
            self.known
                .voice_span_signatures
                .iter()
                .find(|(st, id, s, sp, se, dl, _)| {
                    *st == self.step
                        && *id == media.id
                        && *s == stream
                        && sp == spec
                        && *se == span
                        && *dl == download
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::VoiceSpanSignature {
            step: self.step,
            project: Box::new(p.clone()),
            media: Box::new(media.clone()),
            stream,
            spec: Box::new(spec.clone()),
            span,
            download,
        })))
    }

    pub fn loudness(
        &self,
        p: &Project,
        spec: &PlanSpec,
        history: bool,
    ) -> Ask<Result<Vec<BusLoudness>>> {
        if let Some((_, _, _, r)) = self
            .known
            .loudness
            .iter()
            .find(|(st, sp, h, _)| *st == self.step && sp == spec && *h == history)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Loudness {
            step: self.step,
            project: Box::new(p.clone()),
            spec: Box::new(spec.clone()),
            history,
        })))
    }

    pub fn ducking_graph(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
        d: &Duck,
        range: (i64, i64),
    ) -> Ask<Result<Graph>> {
        if let Some((_, _, _, _, _, r)) =
            self.known
                .ducking_graphs
                .iter()
                .find(|(st, sh, t, dk, rg, _)| {
                    *st == self.step && sh == sheet_id && *t == target && dk == d && *rg == range
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::DuckingGraph {
            step: self.step,
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
            target,
            duck: d.clone(),
            range,
        })))
    }

    pub fn measure_ducking(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
        d: &Duck,
        download: bool,
    ) -> Ask<Result<()>> {
        if let Some((_, _, _, _, _, r)) =
            self.known
                .measured_ducking
                .iter()
                .find(|(st, sh, t, dk, dl, _)| {
                    *st == self.step && sh == sheet_id && *t == target && dk == d && *dl == download
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::MeasureDucking {
            step: self.step,
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
            target,
            duck: d.clone(),
            download,
        })))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn silent_parts(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: SilentTarget,
        settings: &SilenceSettings,
        speech: Option<&SpeechSettings>,
        download: bool,
    ) -> Ask<Result<Vec<(i64, i64)>>> {
        if let Some((_, _, _, _, _, _, r)) =
            self.known
                .silent_parts
                .iter()
                .find(|(st, sh, tg, set, sp, dl, _)| {
                    *st == self.step
                        && sh == sheet_id
                        && *tg == target
                        && set == settings
                        && sp.as_ref() == speech
                        && *dl == download
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SilentParts {
            step: self.step,
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
            target,
            settings: *settings,
            speech: speech.copied(),
            download,
        })))
    }

    pub fn quiet_edges(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        spans: &[(i64, i64)],
        reach_secs: f64,
    ) -> Ask<Result<Vec<(i64, i64)>>> {
        if let Some((_, _, _, _, r)) = self.known.quiet_edges.iter().find(|(st, sh, sp, rc, _)| {
            *st == self.step && sh == sheet_id && sp.as_slice() == spans && *rc == reach_secs
        }) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::QuietEdges {
            step: self.step,
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
            spans: spans.to_vec(),
            reach_secs,
        })))
    }

    pub fn sound_match(
        &self,
        a: &Media,
        b: &Media,
        listen: Listen,
    ) -> Ask<Result<Option<SoundMatch>>> {
        let (ka, kb) = (present_key(a), present_key(b));
        if let Some((_, _, _, r)) = self
            .known
            .sound_matches
            .iter()
            .find(|(x, y, l, _)| *x == ka && *y == kb && *l == listen)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SoundMatch {
            a: Box::new(a.clone()),
            b: Box::new(b.clone()),
            listen,
        })))
    }

    pub fn smart_switch_envelope(
        &self,
        media: &Media,
        stream: u32,
        better: bool,
    ) -> Ask<Result<Arc<SoundEnvelope>>> {
        let key = present_key(media);
        if let Some((_, _, _, r)) = self
            .known
            .smart_switch_envelopes
            .iter()
            .find(|(k, s, b, _)| *k == key && *s == stream && *b == better)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SmartSwitchEnvelope {
            media: Box::new(media.clone()),
            stream,
            better,
        })))
    }

    pub fn picture_stats(&self, media: &Media) -> Ask<Result<Arc<PictureStats>>> {
        let key = present_key(media);
        if let Some((_, r)) = self.known.picture_stats.iter().find(|(k, _)| *k == key) {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::PictureStats {
            media: Box::new(media.clone()),
        })))
    }

    pub fn timeline_colors(&self, p: &Project, sheet_id: &SheetId) -> Ask<TimelineSpace> {
        let colors = p.timeline_colors();
        let media: Vec<_> = p.media.iter().map(|m| (m.id, m.color_space)).collect();
        if let Some((_, _, _, s)) = self
            .known
            .timeline_colors
            .iter()
            .find(|(sh, c, m, _)| sh == sheet_id && *c == colors && *m == media)
        {
            return Ok(*s);
        }
        Err(Missing::Need(Box::new(Need::TimelineColors {
            project: Box::new(p.clone()),
            sheet_id: *sheet_id,
        })))
    }

    pub fn auto_balance(
        &self,
        p: &Project,
        spec: &PlanSpec,
        legacy: bool,
    ) -> Ask<Result<AutoResult>> {
        if let Some((_, _, _, r)) = self
            .known
            .auto_balances
            .iter()
            .find(|(st, sp, lg, _)| *st == self.step && sp == spec && *lg == legacy)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::AutoBalance {
            step: self.step,
            project: Box::new(p.clone()),
            spec: Box::new(spec.clone()),
            legacy,
        })))
    }

    pub fn picked_colors(
        &self,
        p: &Project,
        spec: &PlanSpec,
        places: &[[f64; 2]],
    ) -> Ask<Result<Vec<[f64; 3]>>> {
        if let Some((_, _, _, r)) = self
            .known
            .picked_colors
            .iter()
            .find(|(st, sp, pl, _)| *st == self.step && sp == spec && pl.as_slice() == places)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::PickedColors {
            step: self.step,
            project: Box::new(p.clone()),
            spec: Box::new(spec.clone()),
            places: places.to_vec(),
        })))
    }

    pub fn voice_isolation(&self, download: bool) -> Ask<Result<()>> {
        if let Some((_, r)) = self
            .known
            .voice_isolation
            .iter()
            .find(|(dl, _)| *dl == download)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::VoiceIsolation { download })))
    }

    pub fn ai_upscaler(&self, upscaler: Upscaler, download: bool) -> Ask<Result<()>> {
        if let Some((_, _, r)) = self
            .known
            .ai_upscalers
            .iter()
            .find(|(u, dl, _)| *u == upscaler && *dl == download)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::AiUpscaler {
            upscaler,
            download,
        })))
    }

    pub fn interpolator(&self, retime: Retime, download: bool) -> Ask<Result<()>> {
        if let Some((_, _, r)) = self
            .known
            .interpolators
            .iter()
            .find(|(rt, dl, _)| *rt == retime && *dl == download)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Interpolator {
            retime,
            download,
        })))
    }

    pub fn subjects(
        &self,
        media: &Media,
        subject: Subject,
        look: Look,
        download: bool,
    ) -> Ask<Result<Arc<Detections>>> {
        let key = present_key(media);
        if let Some((_, _, _, _, r)) =
            self.known.subjects.iter().find(|(k, s, l, dl, _)| {
                *k == key && *s == subject && *l == look && *dl == download
            })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Subjects {
            media: Box::new(media.clone()),
            subject,
            look,
            download,
        })))
    }

    pub fn salience(
        &self,
        media: &Media,
        look: Look,
        download: bool,
    ) -> Ask<Result<Arc<Detections>>> {
        let key = present_key(media);
        if let Some((_, _, _, r)) = self
            .known
            .salience
            .iter()
            .find(|(k, l, dl, _)| *k == key && *l == look && *dl == download)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Salience {
            media: Box::new(media.clone()),
            look,
            download,
        })))
    }

    pub fn tracked(
        &self,
        p: &Project,
        media: &Media,
        spec: &PlanSpec,
        follow: Follow,
        download: bool,
    ) -> Ask<Result<Arc<Tracked>>> {
        let key = present_key(media);
        if let Some((_, _, _, _, _, r)) =
            self.known.tracked.iter().find(|(st, k, sp, fl, dl, _)| {
                *st == self.step && *k == key && sp == spec && *fl == follow && *dl == download
            })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Tracked {
            step: self.step,
            project: Box::new(p.clone()),
            media: Box::new(media.clone()),
            spec: Box::new(spec.clone()),
            follow,
            download,
        })))
    }

    pub fn shake(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        look: Shaky,
    ) -> Ask<Result<Arc<Shake>>> {
        let keys: Vec<PresentKey> = media.iter().map(present_key).collect();
        if let Some((_, _, _, _, r)) =
            self.known.shakes.iter().find(|(st, k, sp, lk, _)| {
                *st == self.step && *k == keys && sp == spec && *lk == look
            })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::Shake {
            step: self.step,
            project: Box::new(p.clone()),
            media: media.to_vec(),
            spec: Box::new(spec.clone()),
            look,
        })))
    }

    pub fn lens_distortion(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        frame: i64,
    ) -> Ask<Result<f64>> {
        let keys: Vec<PresentKey> = media.iter().map(present_key).collect();
        if let Some((_, _, _, _, r)) = self
            .known
            .lens_distortions
            .iter()
            .find(|(st, k, sp, fr, _)| *st == self.step && *k == keys && sp == spec && *fr == frame)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::LensDistortion {
            step: self.step,
            project: Box::new(p.clone()),
            media: media.to_vec(),
            spec: Box::new(spec.clone()),
            frame,
        })))
    }

    pub fn window_flow(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        look: WindowLook,
    ) -> Ask<Result<Arc<WindowFlow>>> {
        let keys: Vec<PresentKey> = media.iter().map(present_key).collect();
        if let Some((_, _, _, _, r)) =
            self.known.window_flows.iter().find(|(st, k, sp, lk, _)| {
                *st == self.step && *k == keys && sp == spec && *lk == look
            })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::WindowFlow {
            step: self.step,
            project: Box::new(p.clone()),
            media: media.to_vec(),
            spec: Box::new(spec.clone()),
            look,
        })))
    }

    pub fn subject_masks(
        &self,
        p: &Project,
        spec: &PlanSpec,
        size: vidcut_project::masks::Size,
        subjects: &[Vec<vidcut_project::masks::Point>],
        download: bool,
    ) -> Ask<Result<Vec<Arc<[f32]>>>> {
        if let Some((_, _, _, _, _, r)) =
            self.known
                .subject_masks
                .iter()
                .find(|(st, sp, sz, sb, dl, _)| {
                    *st == self.step
                        && sp == spec
                        && *sz == size
                        && sb.as_slice() == subjects
                        && *dl == download
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SubjectMasks {
            step: self.step,
            project: Box::new(p.clone()),
            spec: Box::new(spec.clone()),
            size,
            subjects: subjects.to_vec(),
            download,
        })))
    }

    pub fn subject_tracks(&self, p: &Project, need: &TrackNeed) -> Ask<Result<Vec<String>>> {
        if let Some((_, _, r)) = self
            .known
            .subject_tracks
            .iter()
            .find(|(st, nd, _)| *st == self.step && nd == need)
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::SubjectTracks {
            step: self.step,
            project: Box::new(p.clone()),
            need: Box::new(need.clone()),
        })))
    }

    pub fn proxy_file(&self, dir: &Path, file: &str) -> Ask<(PathBuf, bool)> {
        let key = (dir.to_path_buf(), file.to_string());
        if let Some(found) = self.known.proxy_files.get(&key) {
            return Ok(found.clone());
        }
        Err(Missing::Need(Box::new(Need::ProxyFile {
            dir: key.0,
            file: key.1,
        })))
    }

    pub fn is_dir(&self, path: &Path) -> Ask<bool> {
        if let Some(&ok) = self.known.is_dir.get(path) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::IsDir {
            path: path.to_path_buf(),
        })))
    }

    pub fn powergrades(&self) -> Ask<Result<PowerGrades>> {
        if let Some(r) = &self.known.powergrades {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::PowerGrades)))
    }

    pub fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        dry_run: bool,
    ) -> Ask<Result<GeneratedProxy>> {
        let key = (self.step, media.id, present_key(media), media.color_space);
        if let Some((_, _, r)) =
            self.known
                .generated_proxies
                .iter()
                .find(|(k, (l, c, d, dr), _)| {
                    *k == key
                        && *l == longest
                        && c.as_deref() == codec
                        && d == dir
                        && *dr == dry_run
                })
        {
            return Ok(r.clone());
        }
        Err(Missing::Need(Box::new(Need::GenerateProxy {
            step: self.step,
            media: Box::new(media.clone()),
            longest,
            codec: codec.map(str::to_string),
            dir: dir.to_path_buf(),
            dry_run,
        })))
    }

    pub fn voiceover<T>(&self, take: VoiceoverTake) -> Ask<T> {
        Err(Missing::Need(Box::new(Need::Voiceover(take))))
    }

    pub fn remove_proxy(&mut self, dir: &Path, file: &str) {
        self.remove_proxies
            .push((dir.to_path_buf(), file.to_string()));
    }
}
