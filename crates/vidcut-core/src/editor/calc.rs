use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vidcut_base::error::{Error, Result};
use vidcut_commands::Response;
use vidcut_commands::steps::Step;
pub use vidcut_edit::EditSettings;
pub use vidcut_edit::ops::gallery::{ExportStillImage, WriteStillSidecar};
use vidcut_edit::ops::markers_pdf::ThumbRgb;
use vidcut_project::cue_text::Encoding;
use vidcut_project::folder::Folder;
use vidcut_project::imported::{Imported, SubtitleWriting, SubtitleWritten, TimelineFile};
use vidcut_project::lookup;
use vidcut_project::measure::PlanSpec;
use vidcut_project::model::{
    ImageSequence, Kept, Media, MediaDetails, MediaId, PowerGrades, PowerGradesDelta, Project,
    SheetId, StillSidecar, SubtitleFileFormat, Title, TrackId,
};
use vidcut_project::speech::SubtitleFormat;
use vidcut_project::subtitles::{Read as SubtitlesRead, Timed as SubtitlesTimed};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Asked, Speech};
use vidcut_project::voices::Signature;

use super::delta::Delta;
use super::env::ProbedMedia;

pub type PresentKey = (PathBuf, u64, i64, Option<ImageSequence>);

pub fn present_key(m: &Media) -> PresentKey {
    (m.path.clone(), m.size, m.mtime_ns, m.sequence.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileWrite {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CopyStill {
    pub from_dir: PathBuf,
    pub to_dir: PathBuf,
    pub name: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NeedKey {
    Transcribe(usize),
    TranscribeFiles(usize),
    HeardSpeech(usize),
    VoiceSignatures(usize, MediaId, u32),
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
        )
    }

    pub fn is_paid(&self) -> bool {
        match self {
            Self::Transcribe { asked, .. } | Self::TranscribeFiles { asked, .. } => {
                asked.model.paid() && asked.model_file.is_none()
            }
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
            Self::VoiceSignatures { .. } => {
                "the audio changed while extracting voice signatures; run it again"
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

#[derive(Debug, Clone, Default)]
pub struct KnownValues {
    pub transcripts: Vec<KnownTranscript>,
    pub file_transcripts: Vec<KnownFileTranscripts>,
    pub heard_speech: Vec<KnownHeardSpeech>,
    pub voice_signatures: Vec<KnownVoiceSignatures>,
    pub probes: HashMap<(PathBuf, Option<Rational>), Result<ProbedMedia>>,
    pub found_files: Vec<KnownFoundFiles>,
    pub folders: HashMap<PathBuf, Result<Folder>>,
    pub media_details: HashMap<PresentKey, Result<MediaDetails>>,
    pub files: HashMap<PathBuf, Result<Vec<u8>>>,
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
    pub file_writes: Vec<FileWrite>,
    pub render_stills: Vec<RenderStillEffect>,
    pub import_stills: Vec<ImportStillEffect>,
    pub copy_stills: Vec<CopyStill>,
    pub export_stills: Vec<ExportStillImage>,
    pub write_sidecars: Vec<WriteStillSidecar>,
}

impl EditEffects {
    pub fn has_file_effects(&self) -> bool {
        !self.file_writes.is_empty()
            || !self.render_stills.is_empty()
            || !self.import_stills.is_empty()
            || !self.copy_stills.is_empty()
            || !self.export_stills.is_empty()
            || !self.write_sidecars.is_empty()
    }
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

impl From<vidcut_project::time::TimeError> for Missing {
    fn from(e: vidcut_project::time::TimeError) -> Self {
        Self::Err(Error::from(e))
    }
}

pub(crate) type Ask<T> = std::result::Result<T, Missing>;

pub(crate) struct CalcCtx<'a> {
    pub settings: &'a EditSettings,
    pub known: &'a KnownValues,
    pub used: &'a mut Vec<UsedTranscript>,
    pub file_writes: &'a mut Vec<FileWrite>,
    pub render_stills: &'a mut Vec<RenderStillEffect>,
    pub import_stills: &'a mut Vec<ImportStillEffect>,
    pub copy_stills: &'a mut Vec<CopyStill>,
    pub export_stills: &'a mut Vec<ExportStillImage>,
    pub write_sidecars: &'a mut Vec<WriteStillSidecar>,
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

    pub fn probe_all(&self, items: &[(PathBuf, Option<Rational>)]) -> Ask<()> {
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

    pub fn find_file(&self, dirs: &[PathBuf], name: &OsStr) -> Ask<Vec<PathBuf>> {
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

    pub fn exists(&self, path: &Path) -> Ask<bool> {
        if let Some(&ok) = self.known.exists.get(path) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::Exists {
            path: path.to_path_buf(),
        })))
    }

    pub fn present_all<'a>(&self, media: impl IntoIterator<Item = &'a Media>) -> Ask<()> {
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

    pub fn parse_otio(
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

    pub fn parse_otio_holds_project(&self, text: &str) -> Ask<bool> {
        if let Some(&ok) = self.known.otio_holds_project.get(text) {
            return Ok(ok);
        }
        Err(Missing::Need(Box::new(Need::ParseOtioHoldsProject {
            text: text.to_string(),
        })))
    }

    pub fn parse_compound_stack(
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

    pub fn parse_editor_title(&self, kept: &Kept, height: u32) -> Ask<Option<Title>> {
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

    pub fn parse_subtitles(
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

    pub fn format_subtitles(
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

    pub fn write_file(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.file_writes.push(FileWrite { path, bytes });
    }

    pub fn copy_still(&mut self, from_dir: &Path, to_dir: &Path, name: &str) {
        self.copy_stills.push(CopyStill {
            from_dir: from_dir.to_path_buf(),
            to_dir: to_dir.to_path_buf(),
            name: name.to_string(),
        });
    }
}
