use std::sync::Arc;

use vidcut_base::error::Error;
use vidcut_commands::Response;
use vidcut_commands::steps::Step;
pub use vidcut_edit::EditSettings;
use vidcut_project::measure::PlanSpec;
use vidcut_project::model::{Media, MediaId, PowerGrades, PowerGradesDelta, Project};
use vidcut_project::transcript::{Asked, Speech};

use super::delta::Delta;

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
}

impl Need {
    pub fn step(&self) -> usize {
        match self {
            Self::Transcribe { step, .. } | Self::TranscribeFiles { step, .. } => *step,
        }
    }

    pub fn is_paid(&self) -> bool {
        let asked = match self {
            Self::Transcribe { asked, .. } | Self::TranscribeFiles { asked, .. } => asked,
        };
        asked.model.paid() && asked.model_file.is_none()
    }

    pub fn conflict_message(&self) -> &'static str {
        match self {
            Self::Transcribe { .. } => {
                "the timeline's sound changed while it was being transcribed; run it again"
            }
            Self::TranscribeFiles { .. } => {
                "the files changed while they were being transcribed; run it again"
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

#[derive(Debug, Clone, Default)]
pub struct KnownValues {
    pub transcripts: Vec<KnownTranscript>,
    pub file_transcripts: Vec<KnownFileTranscripts>,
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
}
