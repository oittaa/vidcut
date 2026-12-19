use std::collections::BTreeMap;
use std::sync::Arc;

use vidcut_base::error::{Error, Result};
use vidcut_commands::Response;
use vidcut_commands::steps::Step;
pub use vidcut_edit::EditSettings;
use vidcut_project::measure::PlanSpec;
use vidcut_project::model::{
    Media, MediaId, PowerGrades, PowerGradesDelta, Project, SheetId, TrackId,
};
use vidcut_project::transcript::{Asked, Speech};
use vidcut_project::voices::Signature;

use super::delta::Delta;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NeedKey {
    Transcribe(usize),
    TranscribeFiles(usize),
    HeardSpeech(usize),
    VoiceSignatures(usize, MediaId, u32),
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
}

impl Need {
    pub fn key(&self) -> NeedKey {
        match self {
            Self::Transcribe { step, .. } => NeedKey::Transcribe(*step),
            Self::TranscribeFiles { step, .. } => NeedKey::TranscribeFiles(*step),
            Self::HeardSpeech { step, .. } => NeedKey::HeardSpeech(*step),
            Self::VoiceSignatures {
                step,
                media,
                stream,
                ..
            } => NeedKey::VoiceSignatures(*step, media.id, *stream),
        }
    }

    pub fn is_paid(&self) -> bool {
        match self {
            Self::Transcribe { asked, .. } | Self::TranscribeFiles { asked, .. } => {
                asked.model.paid() && asked.model_file.is_none()
            }
            Self::HeardSpeech { .. } | Self::VoiceSignatures { .. } => false,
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
            Self::VoiceSignatures { .. } => {
                "the audio changed while extracting voice signatures; run it again"
            }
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

#[derive(Debug, Clone, Default)]
pub struct KnownValues {
    pub transcripts: Vec<KnownTranscript>,
    pub file_transcripts: Vec<KnownFileTranscripts>,
    pub heard_speech: Vec<KnownHeardSpeech>,
    pub voice_signatures: Vec<KnownVoiceSignatures>,
}

impl KnownValues {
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

#[derive(Debug)]
pub struct PgPending {
    pub(crate) lock: Option<std::fs::File>,
    pub(crate) now: PowerGrades,
    pub delta: PowerGradesDelta,
}

#[derive(Debug, Default)]
pub struct EditEffects {
    pub used_transcripts: Vec<UsedTranscript>,
    pub pg: Option<PgPending>,
}

#[derive(Debug)]
pub struct EditOutput {
    pub base_rev: u64,
    pub project: Project,
    pub response: Response,
    pub step: Option<Step>,
    pub effects: EditEffects,
    pub(crate) change: Option<Delta>,
    pub(crate) dry_run: bool,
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

pub(crate) enum Missing {
    Need(Box<Need>),
    Err(Error),
}

impl From<Error> for Missing {
    fn from(e: Error) -> Self {
        Self::Err(e)
    }
}

pub(crate) type Ask<T> = std::result::Result<T, Missing>;

pub(crate) struct CalcCtx<'a> {
    pub settings: &'a EditSettings,
    pub known: &'a KnownValues,
    pub used: &'a mut Vec<UsedTranscript>,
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
}
