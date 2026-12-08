use crate::validate::{GAIN, PAN};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::analysis::{
    self, AudioLevels, Detections, Look, Loudness, PictureStats, SilenceSettings, Span,
    SpeechSettings, VoiceActivity,
};
use crate::change::Change;
use crate::error::{Error, ErrorCode, Result};
use crate::folder::Folder;
use crate::history::{Added, EntryCache, HistoryDb};
use crate::lru::ByBytes;
use crate::model::{
    Clip, ClipAudio, Compound, Effects, Format, Generator, ImageSequence, Kept, Marker, Marks,
    Media, MediaInfo, Picture, Project, Proxy, Subject, SubtitleTrack, Timeline, Title, Track,
    TrackKind, Transition, VideoInfo, WordsChange,
};
use crate::ops::{self, ClipProps, Edge, Source};
use crate::otio;
use crate::render::RenderPlan;
use crate::request::{
    AutomationClear, Changes, Client, ClientKind, ClipPart, ClipRef, Detect, Envelope, FindSpeech,
    HearFrom, ImportMode, NewTrack, OneOrMany, ProjectSet, Request, Response, SourceParams,
    SpeechModel,
};
use crate::retime;
use crate::shared::{Shared, SharedVec};
use crate::steps::{Branch, Mark, Step, Steps, StepsCache, Tree};
use crate::time::{DurationSpec, Rational, TimeContext, TimeSpec, format_timecode, rescale};
use crate::transcript::{self, Speech};
use crate::transcripts;
use crate::validate;

#[derive(Debug, Clone, PartialEq)]
pub struct ProbedMedia {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
    pub info: MediaInfo,
    pub sequence: Option<ImageSequence>,
    pub fingerprint: Option<String>,
    pub subtitles: Option<crate::model::SubtitleFile>,
    pub tags: crate::model::MediaTags,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedProxy {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub made_with: Option<String>,
    pub copies: Option<Copied>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Copied {
    pub down: u64,
    pub down_bytes: u64,
    pub up: u64,
    pub up_bytes: u64,
}

pub trait Env {
    fn probe(&self, path: &Path) -> Result<ProbedMedia>;

    fn probe_sequence(&self, path: &Path, rate: Rational) -> Result<ProbedMedia>;

    fn find_file(&self, dirs: &[PathBuf], name: &OsStr) -> Vec<PathBuf> {
        let names = HashSet::from([name.to_os_string()]);
        self.find_files(dirs, &names)
            .remove(name)
            .unwrap_or_default()
    }

    fn find_files(
        &self,
        dirs: &[PathBuf],
        names: &HashSet<OsString>,
    ) -> HashMap<OsString, Vec<PathBuf>> {
        let mut found: HashMap<OsString, Vec<PathBuf>> = HashMap::new();
        for dir in dirs {
            let mut queue = std::collections::VecDeque::from([(dir.clone(), 0)]);
            while let Some((d, depth)) = queue.pop_front() {
                let Ok(entries) = std::fs::read_dir(&d) else {
                    continue;
                };
                let mut subdirs = Vec::new();
                for e in entries.flatten() {
                    let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                    let name = e.file_name();
                    if !is_dir && names.contains(&name) {
                        found.entry(name).or_default().push(e.path());
                    } else if is_dir && depth < 8 && !name.to_string_lossy().starts_with('.') {
                        subdirs.push(e.path());
                    }
                }
                subdirs.sort();
                queue.extend(subdirs.into_iter().map(|p| (p, depth + 1)));
            }
        }
        found
    }

    fn read_folder(&self, dir: &Path) -> Result<Folder> {
        crate::folder::read(dir)
    }

    fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(format!("{}: {e}", path.display())),
            _ => Error::usage(format!("{}: {e}", path.display())),
        })
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        crate::temp::write(path, bytes)
            .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", path.display())))
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn present(&self, m: &Media) -> bool {
        !crate::store::from_another_system(&m.path) && m.path.is_file()
    }

    fn proxy_present(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>>;

    fn fine_audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>> {
        self.audio_levels(media, stream)
    }

    fn smart_switch_envelope(
        &self,
        media: &Media,
        stream: u32,
        better: bool,
    ) -> Result<Arc<crate::analysis::SoundEnvelope>> {
        let _ = better;
        let levels = self.audio_levels(media, stream)?;
        Ok(Arc::new(crate::analysis::SoundEnvelope {
            per_second: levels.per_second,
            start: levels.start,
            rms: levels.peaks.clone(),
        }))
    }

    fn sound_match(
        &self,
        a: &Media,
        b: &Media,
        listen: crate::analysis::Listen,
    ) -> Result<Option<crate::analysis::SoundMatch>>;

    fn picture_stats(&self, media: &Media) -> Result<Arc<PictureStats>>;

    fn auto_balance(
        &self,
        plan: &RenderPlan,
        legacy: bool,
    ) -> Result<crate::auto_color::AutoResult> {
        let _ = (plan, legacy);
        Err(Error::usage(
            "Auto Color reads the picture in the vidcut program",
        ))
    }

    fn picked_color(&self, plan: &RenderPlan, place: [f64; 2]) -> Result<[f64; 3]> {
        let _ = (plan, place);
        Err(Error::usage(
            "the picker reads the picture in the vidcut program",
        ))
    }

    fn picked_colors(&self, plan: &RenderPlan, places: &[[f64; 2]]) -> Result<Vec<[f64; 3]>> {
        places
            .iter()
            .map(|&place| self.picked_color(plan, place))
            .collect()
    }

    fn still(&self, plan: &RenderPlan, dry_run: bool) -> Result<String> {
        let _ = (plan, dry_run);
        Err(Error::usage("stills are drawn by the vidcut program"))
    }

    fn stills_dir(&self) -> PathBuf {
        self.proxy_dir()
            .with_file_name(crate::preferences::STILLS_FOLDER)
    }

    fn powergrades_dir(&self) -> PathBuf {
        self.proxy_dir().with_file_name("powergrades")
    }

    fn load_powergrades(&self) -> Result<crate::model::PowerGrades> {
        let path = self.powergrades_dir().join("library.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Error::invalid(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(crate::model::PowerGrades::default())
            }
            Err(e) => Err(Error::usage(format!("{}: {e}", path.display()))),
        }
    }

    fn save_powergrades(&self, pg: &crate::model::PowerGrades) -> Result<()> {
        let dir = self.powergrades_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        let path = dir.join("library.json");
        let bytes = serde_json::to_vec_pretty(pg)
            .map_err(|e| Error::internal(format!("saving PowerGrades: {e}")))?;
        crate::temp::write(&path, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))
    }

    fn apply_powergrades_deltas(
        &self,
        deltas: &[(crate::model::PowerGradesDelta, bool)],
    ) -> Result<()> {
        if deltas.is_empty() {
            return Ok(());
        }
        let dir = self.powergrades_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        let path = dir.join("library.json");
        let _guard = crate::temp::lock(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
        let mut pg = self.load_powergrades()?;
        for (delta, forward) in deltas {
            delta.apply(&mut pg, *forward);
        }
        self.save_powergrades(&pg)
    }

    fn copy_still(&self, from_dir: &Path, to_dir: &Path, name: &str) -> Result<()> {
        let src = from_dir.join(name);
        let dst = to_dir.join(name);
        if dst.is_file() || !src.is_file() {
            return Ok(());
        }
        std::fs::create_dir_all(to_dir)
            .map_err(|e| Error::usage(format!("{}: {e}", to_dir.display())))?;
        let bytes =
            std::fs::read(&src).map_err(|e| Error::usage(format!("{}: {e}", src.display())))?;
        crate::temp::write(&dst, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", dst.display())))
    }

    fn subject_masks(
        &self,
        plan: &RenderPlan,
        size: crate::masks::Size,
        subjects: &[Vec<crate::masks::Point>],
        download: bool,
    ) -> Result<Vec<Arc<[f32]>>> {
        let _ = (plan, size, subjects, download);
        Err(Error::usage(
            "the Magic Mask reads the picture in the vidcut program",
        ))
    }

    fn subject_tracks(
        &self,
        need: &TrackNeed,
        each: &mut dyn FnMut(i64, Vec<Arc<[f32]>>) -> Result<()>,
    ) -> Result<()> {
        let _ = (need, each);
        Err(Error::usage(
            "the Magic Mask reads the picture in the vidcut program",
        ))
    }

    fn loudness(&self, plan: &RenderPlan) -> Result<Loudness>;

    fn transcribe(&self, plan: &RenderPlan, asked: &transcript::Asked) -> Result<Arc<Speech>> {
        let _ = (plan, asked);
        Err(Error::usage("speech is transcribed by the vidcut program"))
    }

    fn voice_activity(
        &self,
        media: &Media,
        stream: u32,
        download: bool,
    ) -> Result<Arc<VoiceActivity>> {
        let _ = (media, stream, download);
        Err(Error::usage("speech is detected by the vidcut program"))
    }

    fn voice_isolation(&self, download: bool) -> Result<()> {
        let _ = download;
        Err(Error::usage("voice isolation runs in the vidcut program"))
    }

    fn subjects(
        &self,
        media: &Media,
        subject: Subject,
        look: Look,
        download: bool,
    ) -> Result<Arc<Detections>> {
        let _ = (media, subject, look, download);
        Err(Error::usage(
            "the things in a picture are found by the vidcut program",
        ))
    }

    fn salience(&self, media: &Media, look: Look, download: bool) -> Result<Arc<Detections>> {
        let _ = (media, look, download);
        Err(Error::usage(
            "what stands out in a picture is found by the vidcut program",
        ))
    }

    fn tracked(
        &self,
        media: &Media,
        plan: &RenderPlan,
        follow: crate::analysis::Follow,
        download: bool,
    ) -> Result<Arc<crate::analysis::Tracked>> {
        let _ = (media, plan, follow, download);
        Err(Error::usage(
            "a thing in a picture is followed by the vidcut program",
        ))
    }

    fn shake(
        &self,
        media: &[Media],
        plan: &RenderPlan,
        look: crate::analysis::Shaky,
    ) -> Result<Arc<crate::analysis::Shake>> {
        let _ = (media, plan, look);
        Err(Error::usage(
            "the motion of the camera is measured by the vidcut program",
        ))
    }

    fn lens_distortion(&self, media: &[Media], plan: &RenderPlan, frame: i64) -> Result<f64> {
        let _ = (media, plan, frame);
        Err(Error::usage(
            "lens distortion is measured by the vidcut program",
        ))
    }

    fn window_flow(
        &self,
        media: &[Media],
        plan: &RenderPlan,
        look: crate::analysis::WindowLook,
    ) -> Result<Arc<crate::analysis::WindowFlow>> {
        let _ = (media, plan, look);
        Err(Error::usage("a window is tracked by the vidcut program"))
    }

    fn ai_upscaler(&self, upscaler: crate::model::Upscaler, download: bool) -> Result<()> {
        let _ = (upscaler, download);
        Err(Error::usage("the AI upscalers run in the vidcut program"))
    }

    fn interpolator(&self, retime: crate::model::Retime, download: bool) -> Result<()> {
        let _ = (retime, download);
        Err(Error::usage(
            "the frame interpolation models run in the vidcut program",
        ))
    }

    fn media_details(&self, media: &Media) -> Result<crate::model::MediaDetails> {
        let _ = media;
        Err(Error::usage("files are read by the vidcut program"))
    }

    fn transcripts(&self, media: &Media, stream: u32) -> Result<Vec<crate::transcripts::Kept>> {
        let _ = (media, stream);
        Ok(Vec::new())
    }

    fn audio_plugins(&self) -> crate::plugins::PluginCatalog {
        crate::plugins::PluginCatalog::default()
    }

    fn index_layout(&self, name: &str) -> Option<crate::preferences::IndexColumnLayout> {
        let _ = name;
        None
    }

    fn marker_thumbs(
        &self,
        project: &Project,
        rows: &[ops::index::MarkerRow],
    ) -> Vec<Option<ops::markers_pdf::ThumbRgb>> {
        let _ = (project, rows);
        Vec::new()
    }

    fn project_title(&self) -> Option<String> {
        None
    }

    fn remove_transcript(&self, media: &Media, stream: u32, key: &str) -> Result<()> {
        let _ = (media, stream, key);
        Err(Error::usage("transcripts are kept by the vidcut program"))
    }

    fn transcribe_media(
        &self,
        media: &Media,
        stream: u32,
        plan: &RenderPlan,
        asked: &transcript::Asked,
    ) -> Result<Arc<Speech>> {
        let _ = (media, stream, plan, asked);
        Err(Error::usage("speech is transcribed by the vidcut program"))
    }

    fn transcribe_files(
        &self,
        files: &[(&Media, u32, &RenderPlan)],
        asked: &transcript::Asked,
    ) -> Result<Vec<Arc<Speech>>> {
        files
            .iter()
            .map(|(m, s, plan)| self.transcribe_media(m, *s, plan, asked))
            .collect()
    }

    fn known_voices(&self) -> Result<crate::voices::Library> {
        Ok(crate::voices::Library::default())
    }

    fn save_known_voice(
        &self,
        voice: Option<&str>,
        name: Option<&str>,
        color: Option<String>,
        sample: crate::voices::VoiceSample,
        model: &str,
        dry_run: bool,
    ) -> Result<(crate::voices::KnownVoice, bool, PathBuf)> {
        let _ = (voice, name, color, sample, model, dry_run);
        Err(Error::usage("known voices are kept by the vidcut program"))
    }

    fn voice_signatures(
        &self,
        media: &Media,
        stream: u32,
        plan: &RenderPlan,
        speech: &Speech,
        download: bool,
    ) -> Result<std::collections::BTreeMap<u32, crate::voices::Signature>> {
        let _ = (media, stream, plan, download);
        Ok(speech.signatures.clone())
    }

    fn voice_span_signature(
        &self,
        media: &Media,
        stream: u32,
        plan: &RenderPlan,
        start: f64,
        end: f64,
        download: bool,
    ) -> Result<crate::voices::Signature> {
        let _ = (media, stream, plan, start, end, download);
        Err(Error::usage(
            "voice signatures are measured by the vidcut program",
        ))
    }

    fn proxy_dir(&self) -> PathBuf;

    fn local_stamp(&self) -> String;

    fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        dry_run: bool,
    ) -> Result<GeneratedProxy>;

    fn proxy_rules(&self) -> crate::preferences::Proxies {
        crate::preferences::Proxies::default()
    }

    fn still_duration(&self) -> crate::time::TimeSpec {
        crate::preferences::Editing::default().still_duration
    }

    fn decompose_on_edit(&self) -> bool {
        crate::preferences::Editing::default().decompose_on_edit
    }

    fn create_tracks_on_edit(&self) -> bool {
        crate::preferences::Editing::default().create_tracks_on_edit
    }

    fn automation_glide_ms(&self) -> u32 {
        crate::preferences::Editing::default().automation_glide_ms
    }

    fn follows_edits(&self) -> bool {
        false
    }

    fn printer_lights(&self) -> crate::preferences::ColorPrefs {
        crate::preferences::ColorPrefs::default()
    }

    fn fillers(&self, language: &str) -> Option<Vec<String>> {
        let _ = language;
        None
    }

    fn looks(&self, kind: crate::looks::LookKind) -> crate::looks::Listing {
        let _ = kind;
        crate::looks::Listing::default()
    }

    fn remove_proxy_file(&self, path: &Path) -> Result<()> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::media(format!("{}: {e}", path.display()))),
        }
    }

    fn open_timeline(
        &self,
        path: &Path,
        unpack: Option<&Path>,
        write: bool,
    ) -> Result<TimelineFile> {
        let _ = (unpack, write);
        if is_otioz(path) {
            return Err(Error::usage(format!(
                "{}: .otioz bundles are read by the vidcut program",
                path.display()
            )));
        }
        read_timeline_file(path)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineFile {
    pub text: String,
    pub base: PathBuf,
    pub bundle: Option<Unpacked>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Unpacked {
    pub folder: PathBuf,
    pub files: usize,
    pub bytes: u64,
    pub unpacked: bool,
}

pub fn is_otioz(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("otioz"))
}

pub fn is_timeline_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["otio", "otioz", "otiod"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

pub fn read_timeline_file(path: &Path) -> Result<TimelineFile> {
    let (file, base) = if path.is_dir() {
        (path.join("content.otio"), path.to_path_buf())
    } else {
        let base = path.parent().unwrap_or(Path::new("")).to_path_buf();
        (path.to_path_buf(), base)
    };
    let text = std::fs::read_to_string(&file).map_err(|e| {
        let message = format!("{}: {e}", file.display());
        match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(message),
            _ => Error::usage(message),
        }
    })?;
    Ok(TimelineFile {
        text,
        base,
        bundle: None,
    })
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub step: Step,
    pub change: Change,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powergrades: Option<Box<crate::model::PowerGradesDelta>>,
}

impl Entry {
    pub fn new(label: impl Into<String>, change: Change) -> Self {
        Self {
            step: Step::labeled(label),
            change,
            powergrades: None,
        }
    }
}

impl crate::steps::Node for Entry {
    fn id(&self) -> Option<u64> {
        self.step.id
    }

    fn placed(&self) -> Option<u64> {
        self.step.placed()
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct History {
    pub undo: Vec<Entry>,
    pub redo: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Branch<Entry>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

impl History {
    pub(crate) fn of(mut tree: Tree<Entry>) -> Self {
        let mut redo = tree.line.split_off(tree.done.min(tree.line.len()));
        redo.reverse();
        Self {
            undo: tree.line,
            redo,
            branches: tree.branches,
            marks: tree.marks,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Labels {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Moved {
    Step(Box<Entry>),
    Undo(u32),
    Redo(u32),
    Mark(Mark),
    Unmark(u64),
}

pub const HISTORY_CAP: usize = 1 << 17;
pub const HISTORY_ENTRIES_BYTES: usize = 32 << 20;

pub const EXTERNAL: &str = "Changed outside vidcut";

fn over(len: usize) -> usize {
    if len > HISTORY_CAP {
        len - (HISTORY_CAP - HISTORY_CAP / 10)
    } else {
        0
    }
}

pub struct Editor {
    project: Project,
    history: History,
    moved: Vec<Moved>,
    pub(crate) db: Option<HistoryDb>,
    base_counts: (usize, usize),
    db_generation: u64,
    saved: Option<Project>,
    entry_cache: EntryCache,
    opened: Option<u64>,
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

type PgDeltaOp = (crate::model::PowerGradesDelta, bool);
type Stepped = (Project, History, Vec<Step>, Vec<PgDeltaOp>);

impl Editor {
    pub fn new(project: Project, mut history: History) -> Self {
        history.undo.drain(..over(history.undo.len()));
        Self {
            project,
            history,
            moved: Vec::new(),
            db: None,
            base_counts: (0, 0),
            db_generation: 0,
            saved: None,
            entry_cache: Mutex::new(ByBytes::new()),
            opened: None,
        }
    }

    pub fn opened_at(&mut self, ms: u64) {
        self.opened = Some(ms);
    }

    pub(crate) fn on_db(
        project: Project,
        db: HistoryDb,
        base_counts: (usize, usize),
        db_generation: u64,
        saved: Option<Project>,
    ) -> Self {
        Self {
            db: Some(db),
            base_counts,
            db_generation,
            saved,
            ..Self::new(project, History::default())
        }
    }

    pub fn close_db(&self) {
        if let Some(db) = &self.db {
            db.close();
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub(crate) fn saved_state(&self) -> Option<&Project> {
        self.saved.as_ref()
    }

    pub(crate) fn has_db(&self) -> bool {
        self.db.is_some()
    }

    pub(crate) fn db_generation(&self) -> u64 {
        self.db_generation
    }

    pub(crate) fn held(&self) -> &History {
        &self.history
    }

    pub(crate) fn moved(&self) -> &[Moved] {
        &self.moved
    }

    pub(crate) fn commit_saved(
        &mut self,
        db: HistoryDb,
        base_counts: (usize, usize),
        db_generation: u64,
        project: Project,
        added: Vec<Added>,
    ) {
        self.moved.clear();
        self.history = History::default();
        if self.db.as_ref().is_none_or(|d| d.path() != db.path()) {
            self.db = Some(db);
        }
        self.base_counts = base_counts;
        self.db_generation = db_generation;
        self.saved = Some(project);
        if !added.is_empty() {
            let mut cache = self.entry_cache.lock().unwrap_or_else(|e| e.into_inner());
            for (seq, entry, bytes) in added {
                cache.insert((db_generation, seq), entry, bytes);
            }
            cache.fit(HISTORY_ENTRIES_BYTES);
        }
    }

    pub fn history_counts(&self) -> (usize, usize) {
        let Some(_) = &self.db else {
            return (self.history.undo.len(), self.history.redo.len());
        };
        let (mut u, mut r) = self.base_counts;
        for m in &self.moved {
            match m {
                Moved::Step(_) => (u, r) = (u + 1, 0),
                Moved::Undo(n) => {
                    let n = (*n as usize).min(u);
                    (u, r) = (u - n, r + n);
                }
                Moved::Redo(n) => {
                    let n = (*n as usize).min(r);
                    (u, r) = (u + n, r - n);
                }
                Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        (u, r)
    }

    pub fn pending(&self) -> bool {
        !self.moved.is_empty()
    }

    pub fn unsaved(&self) -> (u64, usize) {
        (self.project.rev, self.moved.len())
    }

    pub fn on_its_file(&self) -> bool {
        self.db.is_some() && self.moved.is_empty()
    }

    pub fn history_view(&self, n: usize) -> Result<History> {
        let (undo, redo) = self.view(
            n,
            |db, nu, nr| db.top(nu, nr, Some(&self.entry_cache)),
            Entry::clone,
        )?;
        Ok(History {
            undo,
            redo,
            ..History::default()
        })
    }

    pub fn history_labels(&self, n: usize) -> Result<Labels> {
        let (undo, redo) = self.view(n, HistoryDb::top_labels, |e| e.step.label.clone())?;
        Ok(Labels { undo, redo })
    }

    pub fn history_steps(&self, cache: &mut StepsCache) -> Result<Steps> {
        let Some(db) = &self.db else {
            let mut steps = Steps::default();
            for e in &self.history.undo {
                steps.place(e.step.clone());
            }
            let done = steps.done;
            for e in self.history.redo.iter().rev() {
                steps.place(e.step.clone());
            }
            steps.done = done;
            for m in &self.history.marks {
                steps.mark(m.clone());
            }
            return Ok(steps);
        };
        let mut steps = match db.steps_now(cache)? {
            true => cache.steps.clone(),
            false => Steps::default(),
        };
        for m in &self.moved {
            match m {
                Moved::Step(e) => steps.place(e.step.clone()),
                Moved::Undo(n) => steps.back(*n as usize),
                Moved::Redo(n) => steps.forward(*n as usize),
                Moved::Mark(m) => steps.mark(m.clone()),
                Moved::Unmark(id) => steps.unmark(*id),
            }
        }
        Ok(steps)
    }

    pub fn project_at(&self, step: usize) -> Result<Project> {
        let (u, _) = self.history_counts();
        self.project_between(self.project.clone(), u, step)
    }

    pub fn project_between(&self, start: Project, from: usize, to: usize) -> Result<Project> {
        let (u, r) = self.history_counts();
        if from.max(to) > u + r {
            return Err(Error::invalid(format!(
                "no step {}: the undo history has {}",
                from.max(to),
                u + r
            )));
        }
        let (lo, hi) = (from.min(to), from.max(to));
        if lo < u && hi > u {
            return Err(Error::internal(
                "a step on the other side of the current one",
            ));
        }
        let entries = self.entries_between(lo, hi, u)?;
        let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
        let mut project = start;
        if to < from {
            for e in entries.iter().rev() {
                undo_step(&mut project, &e.change, false).map_err(fits)?;
            }
        } else {
            for e in &entries {
                undo_step(&mut project, &e.change, true).map_err(fits)?;
            }
        }
        Ok(project)
    }

    fn entries_between(&self, lo: usize, hi: usize, u: usize) -> Result<Vec<Entry>> {
        if lo == hi {
            return Ok(Vec::new());
        }
        if let Some(db) = &self.db
            && self.moved.is_empty()
        {
            return db.between(lo, hi, Some(&self.entry_cache));
        }
        if hi <= u {
            let h = self.history_view(u - lo)?;
            return Ok(h.undo.into_iter().take(hi - lo).collect());
        }
        let mut redo = self.history_view(hi - u)?.redo;
        redo.reverse();
        Ok(redo.into_iter().skip(lo - u).collect())
    }

    fn view<T: Clone>(
        &self,
        n: usize,
        top: impl Fn(&HistoryDb, usize, usize) -> Result<(Vec<T>, Vec<T>)>,
        of: impl Fn(&Entry) -> T,
    ) -> Result<(Vec<T>, Vec<T>)> {
        let newest = |v: &[T]| v[v.len().saturating_sub(n)..].to_vec();
        let Some(db) = &self.db else {
            let all = |v: &[Entry]| v.iter().map(&of).collect::<Vec<_>>();
            return Ok((
                newest(&all(&self.history.undo)),
                newest(&all(&self.history.redo)),
            ));
        };
        let k = n + self.moved.len();
        let (mut undo, mut redo) = top(db, k, k)?;
        undo.reverse();
        redo.reverse();
        for m in &self.moved {
            match m {
                Moved::Step(e) => {
                    undo.push(of(e));
                    redo.clear();
                }
                Moved::Undo(n) => shift(*n, &mut undo, &mut redo),
                Moved::Redo(n) => shift(*n, &mut redo, &mut undo),
                Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        Ok((newest(&undo), newest(&redo)))
    }

    fn push(&mut self, mut entry: Entry) {
        if self.db.is_none() && entry.step.id.is_none() {
            let next = self
                .history
                .undo
                .iter()
                .chain(&self.history.redo)
                .filter_map(|e| e.step.id)
                .max()
                .unwrap_or(0)
                + 1;
            entry.step.id = Some(next);
        }
        self.moved.push(Moved::Step(Box::new(entry.clone())));
        if self.db.is_none() {
            self.history.undo.push(entry);
            self.history.redo.clear();
            let over = over(self.history.undo.len());
            self.history.undo.drain(..over);
        }
    }

    pub fn apply(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
    ) -> Result<Response> {
        envelope.check_rev(self.project.rev)?;
        let Envelope {
            request,
            dry_run,
            client,
            ..
        } = envelope;
        if let Request::HistoryGet {
            from,
            limit,
            since,
            branch,
        } = request
        {
            let steps = self.history_steps(&mut StepsCache::default())?;
            let mut result = crate::steps::listing(&steps, from, limit, &self.project);
            match (since, branch) {
                (Some(step), Some(id)) => {
                    let k = step
                        .checked_sub(1)
                        .ok_or_else(|| Error::invalid("a version's steps count from 1"))?;
                    let then = crate::past::Past::default().version_at(self, id, k)?;
                    result["since"] =
                        crate::steps::since_version(&then, &self.project, id).json(step);
                }
                (Some(step), None) => {
                    let then = self.project_at(step)?;
                    result["since"] =
                        crate::steps::since_step(&then, &self.project, step, steps.done).json(step);
                }
                (None, Some(_)) => {
                    return Err(Error::usage("`branch` goes with `since`"));
                }
                (None, None) => {}
            }
            return Ok(Response {
                rev: self.project.rev,
                changes: Changes::default(),
                result,
                dry_run: false,
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        if !request.is_mutation() {
            let result = query(
                &self.project,
                &Labels::default(),
                &request,
                env,
                playhead,
                dry_run,
            )?;
            return Ok(Response {
                rev: self.project.rev,
                changes: Changes::default(),
                result,
                dry_run: dry_run
                    && matches!(
                        request,
                        Request::SubtitlesExport { .. }
                            | Request::TimelineIndex { out: Some(_), .. }
                            | Request::MarkersExport { .. }
                            | Request::DynamicsPresetsSave { .. }
                    ),
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        match request {
            Request::HistoryUndo { steps } => return self.step_history(steps, true, dry_run, env),
            Request::HistoryRedo { steps } => return self.step_history(steps, false, dry_run, env),
            Request::HistoryGo { step } => return self.go_to(step, dry_run, env),
            Request::HistoryMark { step, name } => return self.mark(step, Some(name), dry_run),
            Request::HistoryUnmark { step } => return self.mark(step, None, dry_run),
            Request::HistoryRestore { branch } => return self.restore(branch, dry_run, env),
            Request::HistoryRevert { step } => return self.revert(step, client, dry_run, env),
            Request::RenderEnded { .. } => return self.recorded(&request, dry_run),
            _ => {}
        }
        let mut working = self.project.clone();
        let before_pg = match uses_powergrades(&request) {
            true => Some(env.load_powergrades()?),
            false => None,
        };
        let mut working_pg = before_pg.clone().unwrap_or_default();
        let mut parts = Vec::new();
        let result = match &request {
            Request::Apply { commands, .. } => batch(
                &mut working,
                &mut working_pg,
                commands,
                env,
                playhead,
                dry_run,
                Some(&mut parts),
            )?,
            _ => mutate(
                &mut working,
                &mut working_pg,
                &request,
                env,
                playhead,
                dry_run,
            )?,
        };
        ops::linked::end_lone(&mut working);
        ops::shared::synced(&mut working);
        if masked(&working) {
            masks_refreshed(&mut working);
        }
        ops::grade_versions::linked(&self.project, &mut working);
        ops::clip_filter::after_edit(&self.project, &mut working, now_ms());
        need_timeline(&mut working)?;
        let label = match (&request, parts.as_slice()) {
            (Request::Apply { label: None, .. }, [one]) => one.clone(),
            (Request::Apply { label: None, .. }, [first, rest @ ..]) => {
                format!("{first} and {} more", rest.len())
            }
            _ => label_of(&request, &self.project, playhead),
        };
        let moved = playhead
            .filter(|_| env.follows_edits())
            .zip(moved_to(&request, &result, &working));
        let step = Step {
            label,
            kind: Some(request.method()),
            by: client,
            request: crate::steps::Call::of(&request),
            parts,
            playhead: moved.map(|(before, after)| [before, after]),
            ..Step::default()
        };
        let mut warnings = Vec::new();
        let dropped = otio::transitions::prune(&mut working);
        if dropped > 0 {
            warnings.push(otio::transitions::dropped(dropped));
        }
        ops::nested::ends_kept(&mut working);
        ops::nested::synced(&mut working);
        ops::layers::settle(&mut working);
        drop_unused_removed(&mut working);
        let problems = match touches_timelines(&request) {
            true => validate::everywhere(&working),
            false => validate::violations(&working),
        };
        if !problems.is_empty() {
            return Err(Error::internal(format!(
                "{} would break project invariants (a vidcut bug): {}",
                request.method(),
                problems.join("; ")
            )));
        }
        let pg_change = before_pg
            .as_ref()
            .and_then(|b| crate::model::PowerGradesDelta::between(b, &working_pg))
            .map(|d| (env, d));
        self.commit_with_pg(working, step, result, warnings, dry_run, pg_change)
    }

    fn commit_with_pg(
        &mut self,
        mut working: Project,
        step: Step,
        result: Value,
        warnings: Vec<String>,
        dry_run: bool,
        pg_change: Option<(&dyn Env, crate::model::PowerGradesDelta)>,
    ) -> Result<Response> {
        ops::position_lock::check(&self.project, &working)?;
        let changes = diff(&self.project, &working);
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings,
            });
        }
        let (clips, spans) = crate::steps::places(&self.project, &working);
        let change = match (changed(&mut self.project, &mut working), &pg_change) {
            (Some(c), _) => c,
            (None, Some(_)) => Change::Fields(BTreeMap::new()),
            (None, None) => {
                return Ok(Response {
                    rev: self.project.rev,
                    changes,
                    result,
                    dry_run: false,
                    via: String::new(),
                    warnings: Vec::new(),
                });
            }
        };
        let powergrades = match pg_change {
            Some((env, delta)) => {
                env.apply_powergrades_deltas(&[(delta.clone(), true)])?;
                Some(Box::new(delta))
            }
            None => None,
        };
        let now = now_ms();
        working.rev = self.project.rev + 1;
        working.edited = Some(now);
        self.project = working;
        self.push(Entry {
            step: Step {
                time: Some(now),
                opened: self.opened,
                clips,
                spans,
                ..step
            },
            change,
            powergrades,
        });
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run: false,
            via: String::new(),
            warnings,
        })
    }

    fn step_id(steps: &Steps, at: usize) -> Result<u64> {
        if at == 0 {
            return Ok(0);
        }
        let s = steps.line.get(at - 1).ok_or_else(|| {
            Error::invalid(format!(
                "no step {at}: the undo history has {}",
                steps.line.len()
            ))
        })?;
        s.id.ok_or_else(|| {
            Error::invalid(format!(
                "step {at} was made before steps could be named; name a later one"
            ))
        })
    }

    fn mark(
        &mut self,
        step: Option<usize>,
        name: Option<String>,
        dry_run: bool,
    ) -> Result<Response> {
        let steps = self.history_steps(&mut StepsCache::default())?;
        let at = step.unwrap_or(steps.done);
        let id = Self::step_id(&steps, at)?;
        let name = name.map(|n| n.trim().to_string());
        if name.as_deref() == Some("") {
            return Err(Error::usage("a version needs a name"));
        }
        let was = steps.named(id).map(String::from);
        if name.is_none() && was.is_none() {
            return Err(Error::invalid(format!("step {at} has no name")));
        }
        if !dry_run {
            let moved = match &name {
                Some(n) => Moved::Mark(Mark {
                    step: id,
                    name: n.clone(),
                    time: Some(now_ms()),
                }),
                None => Moved::Unmark(id),
            };
            if self.db.is_none() {
                self.history.marks.retain(|m| m.step != id);
                if let Moved::Mark(m) = &moved {
                    self.history.marks.push(m.clone());
                }
            }
            self.moved.push(moved);
        }
        Ok(Response {
            rev: self.project.rev,
            changes: Changes::default(),
            result: json!({ "step": at, "name": name, "was": was }),
            dry_run,
            via: String::new(),
            warnings: Vec::new(),
        })
    }

    fn restore(&mut self, id: u64, dry_run: bool, env: &dyn Env) -> Result<Response> {
        if self.db.is_none() {
            return Err(Error::invalid(
                "this project's undo history isn't saved yet, so it keeps no versions",
            ));
        }
        let chain = self.chain(id).map_err(|e| match e.code {
            ErrorCode::NotFound => Error::not_found(format!(
                "no version {id} to restore: history.get lists them in branches"
            )),
            _ => e,
        })?;
        let after = chain[0].0;
        let (u, _) = self.history_counts();
        let (mut project, back, mut pg_ops) = match after.cmp(&u) {
            std::cmp::Ordering::Less => {
                let (p, _, _, pg) = self.stepped((u - after) as u32, true)?;
                (p, Some(Moved::Undo((u - after) as u32)), pg)
            }
            std::cmp::Ordering::Greater => {
                let (p, _, _, pg) = self.stepped((after - u) as u32, false)?;
                (p, Some(Moved::Redo((after - u) as u32)), pg)
            }
            std::cmp::Ordering::Equal => (self.project.clone(), None, Vec::new()),
        };
        let mut moved: Vec<Moved> = back.into_iter().collect();
        let at = climb_with_pg(
            &chain,
            &mut project,
            usize::MAX,
            &mut moved,
            Some(&mut pg_ops),
        )?;
        let labels: Vec<&str> = chain
            .iter()
            .flat_map(|(_, entries)| entries.iter().map(|e| e.step.label.as_str()))
            .collect();
        let changes = diff(&self.project, &project);
        let result = json!({ "restored": labels, "at": at });
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        env.apply_powergrades_deltas(&pg_ops)?;
        let now = now_ms();
        project.rev = self.project.rev + 1;
        project.edited = Some(now);
        self.project = project;
        self.moved.extend(moved.into_iter().map(|m| match m {
            Moved::Step(mut e) => {
                e.step.restored = Some(now);
                Moved::Step(e)
            }
            m => m,
        }));
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run: false,
            via: String::new(),
            warnings: Vec::new(),
        })
    }

    pub fn chain(&self, id: u64) -> Result<Chain> {
        let missing = || {
            Error::not_found(format!(
                "no version {id}: history.get lists them in branches"
            ))
        };
        let Some(db) = &self.db else {
            return Err(missing());
        };
        db.chain(id)?.ok_or_else(missing)
    }

    fn revert(
        &mut self,
        step: usize,
        client: Option<Client>,
        dry_run: bool,
        env: &dyn Env,
    ) -> Result<Response> {
        let (u, _) = self.history_counts();
        if u == 0 {
            return Err(Error::invalid("there are no steps to revert"));
        }
        if step == 0 || step > u {
            return Err(Error::invalid(format!(
                "step {step} isn't done: only steps 1 to {u} can be reverted"
            )));
        }
        let view = self.history_view(u - step + 1)?;
        let (target, later) = view
            .undo
            .split_first()
            .ok_or_else(|| Error::internal("the undo history is shorter than it says"))?;
        let ours = |c: &Change| -> Vec<Vec<String>> {
            c.touched()
                .into_iter()
                .filter(|p| {
                    !matches!(
                        p.first().map(String::as_str),
                        Some("next_id" | "edited" | "rev")
                    )
                })
                .collect()
        };
        let mine = ours(&target.change);
        for (j, e) in later.iter().enumerate() {
            if target.powergrades.is_some() && e.powergrades.is_some() {
                return Err(Error::conflict(format!(
                    "can't revert step {step}: step {} (\u{201c}{}\u{201d}) changed PowerGrades since",
                    step + 1 + j,
                    e.step.label,
                )));
            }
            if let Some(path) = crate::change::overlap(&mine, &ours(&e.change)) {
                return Err(Error::conflict(format!(
                    "can't revert step {step}: step {} (\u{201c}{}\u{201d}) changed {} since",
                    step + 1 + j,
                    e.step.label,
                    what(&self.project, path)
                )));
            }
        }
        let mut working = self.project.clone();
        if let Err(e) = undo_step(&mut working, &target.change, false) {
            let why = match self.in_the_way(&target.change, later) {
                Some(j) => format!(
                    "step {} (\u{201c}{}\u{201d}) changed what is around it since",
                    step + 1 + j,
                    later[j].step.label
                ),
                None => e,
            };
            return Err(Error::conflict(format!("can't revert step {step}: {why}")));
        }
        working.next_id = self.project.next_id.clone();
        let mut warnings = Vec::new();
        let dropped = otio::transitions::prune(&mut working);
        if dropped > 0 {
            warnings.push(otio::transitions::dropped(dropped));
        }
        ops::nested::synced(&mut working);
        drop_unused_removed(&mut working);
        let problems = validate::everywhere(&working);
        if !problems.is_empty() {
            return Err(Error::conflict(format!(
                "can't revert step {step}: the project would be broken: {}",
                problems.join("; ")
            )));
        }
        let pg_change = target.powergrades.as_ref().map(|pg| {
            let inverted = crate::model::PowerGradesDelta {
                albums: pg
                    .albums
                    .iter()
                    .map(|(id, a, b)| (id.clone(), b.clone(), a.clone()))
                    .collect(),
                stills: pg
                    .stills
                    .iter()
                    .map(|(id, a, b)| (id.clone(), b.clone(), a.clone()))
                    .collect(),
            };
            (env, inverted)
        });
        let label = format!("Revert \u{201c}{}\u{201d}", target.step.label);
        let result = json!({ "reverted": step, "label": target.step.label });
        self.commit_with_pg(
            working,
            Step {
                label,
                kind: Some("history.revert".into()),
                by: client,
                request: crate::steps::Call::of(&Request::HistoryRevert { step }),
                ..Step::default()
            },
            result,
            warnings,
            dry_run,
            pg_change,
        )
    }

    fn in_the_way(&self, change: &Change, later: &[Entry]) -> Option<usize> {
        let mut then = self.project.clone();
        for (j, e) in later.iter().enumerate().rev() {
            undo_step(&mut then, &e.change, false).ok()?;
            if undo_step(&mut then.clone(), change, false).is_ok() {
                return Some(j);
            }
        }
        None
    }

    pub fn record_external(&mut self, project: Project) {
        let mut project = project;
        let (clips, spans) = crate::steps::places(&self.project, &project);
        let kind = Some("file".to_string());
        let change = changed(&mut self.project, &mut project)
            .unwrap_or_else(|| Change::Fields(Default::default()));
        let now = now_ms();
        project.rev = project.rev.max(self.project.rev + 1);
        if project.edited == self.project.edited {
            project.edited = Some(now);
        }
        self.project = project;
        self.push(Entry {
            step: Step {
                label: EXTERNAL.into(),
                kind,
                by: Some(Client::new(ClientKind::File, None)),
                time: Some(now),
                opened: self.opened,
                clips,
                spans,
                ..Step::default()
            },
            change,
            powergrades: None,
        });
    }

    fn go_to(&mut self, step: usize, dry_run: bool, env: &dyn Env) -> Result<Response> {
        let (u, r) = self.history_counts();
        match step {
            s if s > u + r => Err(Error::invalid(format!(
                "no step {step}: the undo history has {}",
                u + r
            ))),
            s if s < u => self.step_history((u - s) as u32, true, dry_run, env),
            s if s > u => self.step_history((s - u) as u32, false, dry_run, env),
            _ => Ok(Response {
                rev: self.project.rev,
                changes: Changes::default(),
                result: json!({ "at": u }),
                dry_run,
                via: String::new(),
                warnings: Vec::new(),
            }),
        }
    }

    fn stepped(&self, steps: u32, undo: bool) -> Result<Stepped> {
        let (u, r) = self.history_counts();
        let available = if undo { u } else { r };
        if available < steps as usize || steps == 0 {
            return Err(Error::invalid(format!(
                "cannot {} {steps} step(s): {available} available",
                if undo { "undo" } else { "redo" }
            )));
        }
        let mut project = self.project.clone();
        #[cfg(debug_assertions)]
        let mut json = to_json(&self.project);
        let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
        let mut history = match self.db {
            None => self.history.clone(),
            Some(_) => self.history_view(steps as usize)?,
        };
        let mut moved = Vec::new();
        let mut pg_ops = Vec::new();
        for _ in 0..steps {
            let (from, to) = if undo {
                (&mut history.undo, &mut history.redo)
            } else {
                (&mut history.redo, &mut history.undo)
            };
            let entry = from.pop().expect("checked");
            undo_step(&mut project, &entry.change, !undo).map_err(fits)?;
            #[cfg(debug_assertions)]
            entry.change.apply(&mut json, !undo).map_err(fits)?;
            if let Some(pg) = &entry.powergrades {
                pg_ops.push(((**pg).clone(), !undo));
            }
            moved.push(entry.step.clone());
            to.push(entry);
        }
        #[cfg(debug_assertions)]
        assert!(
            serde_json::from_value::<Project>(json).is_ok_and(|q| q == project),
            "the undo step makes another project as JSON"
        );
        Ok((project, history, moved, pg_ops))
    }

    fn recorded(&mut self, request: &Request, dry_run: bool) -> Result<Response> {
        let mut working = self.project.clone();
        let result = ops::render::change(&mut working, request)?;
        let changes = diff(&self.project, &working);
        if !dry_run {
            working.rev = self.project.rev + 1;
            self.project = working;
        }
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run,
            via: String::new(),
            warnings: Vec::new(),
        })
    }

    fn step_history(
        &mut self,
        steps: u32,
        undo: bool,
        dry_run: bool,
        env: &dyn Env,
    ) -> Result<Response> {
        let (mut project, history, moved, pg_ops) = self.stepped(steps, undo)?;
        let changes = diff(&self.project, &project);
        let (u, _) = self.history_counts();
        let at = if undo {
            u - steps as usize
        } else {
            u + steps as usize
        };
        let labels: Vec<&str> = moved.iter().map(|s| s.label.as_str()).collect();
        let (clips, spans) = crate::steps::union(&moved);
        let mut result = json!({
            if undo { "undone" } else { "redone" }: labels,
            "at": at,
            "clips": clips,
            "spans": spans,
        });
        if let Some([before, after]) = moved.iter().rev().find_map(|s| s.playhead) {
            result["playhead"] = json!(if undo { before } else { after });
        }
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        env.apply_powergrades_deltas(&pg_ops)?;
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms());
        self.project = project;
        if self.db.is_none() {
            self.history = history;
        }
        self.moved.push(if undo {
            Moved::Undo(steps)
        } else {
            Moved::Redo(steps)
        });
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run: false,
            via: String::new(),
            warnings: Vec::new(),
        })
    }
}

pub fn moved_to(request: &Request, result: &Value, p: &Project) -> Option<i64> {
    let moves = match request {
        Request::SubtitlesImport { .. }
        | Request::EditDelete { .. }
        | Request::EditDeleteRange { .. }
        | Request::EditCut { .. }
        | Request::EditCloseGap { .. }
        | Request::EditDeleteGaps {}
        | Request::EditTrimToPlayhead { .. } => result.get("playhead").is_some(),
        Request::EditAppend { .. }
        | Request::EditPlaceOnTop { .. }
        | Request::EditSmartInsert { .. }
        | Request::EditInsert { .. }
        | Request::EditFitToFill { .. }
        | Request::EditOverwrite { .. }
        | Request::EditRippleOverwrite { .. }
        | Request::EditCloseUp { .. }
        | Request::EditSourceOverwrite { .. }
        | Request::EditPaste { .. } => true,
        _ => false,
    };
    if !moves {
        return None;
    }
    if let Some(at) = result["playhead"].as_i64() {
        return Some(at);
    }
    let placed: Vec<&str> = match &result["clips"] {
        Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
        _ => result["clip"].as_str().into_iter().collect(),
    };
    placed
        .into_iter()
        .filter_map(|id| p.any_clip(id))
        .map(crate::model::Clip::end)
        .max()
}

fn what(p: &Project, path: &[String]) -> String {
    for part in path.iter().rev() {
        if let Some(c) = p.clip(part) {
            return p.clip_name(c).unwrap_or_else(|| part.clone());
        }
        if let Some(m) = p.media(part) {
            return m.name.clone();
        }
        if p.markers.iter().any(|k| &k.id == part) || p.track(part).is_some() {
            return part.clone();
        }
        if let Some(c) = p.cue(part) {
            return format!(
                "\"{}\"",
                crate::subtitles::plain(&c.text).replace('\n', " ")
            );
        }
        if let Some(t) = p.subtitle_track(part) {
            return t.display_name();
        }
    }
    path.last().cloned().unwrap_or_default()
}

fn shift<T>(n: u32, from: &mut Vec<T>, to: &mut Vec<T>) {
    for _ in 0..n {
        let Some(e) = from.pop() else { return };
        to.push(e);
    }
}

fn to_json(p: &Project) -> Value {
    serde_json::to_value(p).expect("a project is JSON")
}

fn changed(before: &mut Project, after: &mut Project) -> Option<Change> {
    let change = project_change(before, after);
    debug_assert_eq!(change, Change::between(&to_json(before), &to_json(after)));
    change
}

fn project_change(a: &mut Project, b: &mut Project) -> Option<Change> {
    use std::mem::take;
    let mut media = (take(&mut a.media), take(&mut b.media));
    let (mut tl_a, mut k_a) = a.take_sheets();
    let (mut tl_b, mut k_b) = b.take_sheets();
    let mut stills = (take(&mut a.stills), take(&mut b.stills));
    let mut shared_nodes = (take(&mut a.shared_nodes), take(&mut b.shared_nodes));
    let mut memories = (take(&mut a.memories), take(&mut b.memories));
    let mut color_groups = (take(&mut a.color_groups), take(&mut b.color_groups));
    let mut groups = (take(&mut a.groups), take(&mut b.groups));
    let mut queue = (take(&mut a.queue), take(&mut b.queue));
    let rest = leaf(a, b);
    let lists = [
        (
            "media",
            diff_vec(&mut media.0, &mut media.1, |a, b| {
                Change::of_items(a, b, |m| &m.id, leaf)
            }),
        ),
        (
            "timelines",
            listed(&mut tl_a, &mut tl_b, |a, b| {
                Change::of_items(a, b, |t| &t.id, timeline_change)
            }),
        ),
        (
            "compounds",
            listed(&mut k_a, &mut k_b, |a, b| {
                Change::of_items(a, b, |k| &k.id, compound_change)
            }),
        ),
        (
            "stills",
            listed_vec(&mut stills.0, &mut stills.1, |a, b| {
                Change::of_items(a, b, |s| &s.id, leaf)
            }),
        ),
        (
            "shared_nodes",
            listed_vec(&mut shared_nodes.0, &mut shared_nodes.1, leaf),
        ),
        (
            "memories",
            listed_vec(&mut memories.0, &mut memories.1, leaf),
        ),
        (
            "color_groups",
            listed_vec(&mut color_groups.0, &mut color_groups.1, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "groups",
            listed_vec(&mut groups.0, &mut groups.1, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "queue",
            listed_vec(&mut queue.0, &mut queue.1, |a, b| {
                Change::of_items(a, b, |j| &j.id, leaf)
            }),
        ),
    ];
    (a.media, b.media) = media;
    (a.stills, b.stills) = stills;
    (a.shared_nodes, b.shared_nodes) = shared_nodes;
    (a.memories, b.memories) = memories;
    (a.color_groups, b.color_groups) = color_groups;
    (a.groups, b.groups) = groups;
    (a.queue, b.queue) = queue;
    a.put_sheets(tl_a, k_a);
    b.put_sheets(tl_b, k_b);
    joined(rest, lists)
}

fn diff_vec<T: serde::Serialize + Clone + PartialEq>(
    a: &mut SharedVec<T>,
    b: &mut SharedVec<T>,
    items: impl FnOnce(&mut [T], &mut [T]) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    items(a, b)
}

fn listed<T: serde::Serialize + Clone + PartialEq>(
    a: &mut SharedVec<T>,
    b: &mut SharedVec<T>,
    items: impl FnOnce(&mut SharedVec<T>, &mut SharedVec<T>) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(&**a)),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(&**b)),
        }),
        (false, false) => items(a, b),
    }
}

fn listed_vec<T: serde::Serialize + PartialEq>(
    a: &mut Vec<T>,
    b: &mut Vec<T>,
    items: impl FnOnce(&mut Vec<T>, &mut Vec<T>) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(&*a)),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(&*b)),
        }),
        (false, false) => items(a, b),
    }
}

fn tracks_markers_change(
    tracks: (&mut SharedVec<Track>, &mut SharedVec<Track>),
    markers: (&mut Vec<Marker>, &mut Vec<Marker>),
    subtitles: Option<(&mut SharedVec<SubtitleTrack>, &mut SharedVec<SubtitleTrack>)>,
    rest: Option<Change>,
    skip_empty_tracks: bool,
) -> Option<Change> {
    let tracks_change = if skip_empty_tracks {
        listed(tracks.0, tracks.1, |a, b| {
            Change::of_items(a, b, |t| &t.id, track_change)
        })
    } else {
        diff_vec(tracks.0, tracks.1, |a, b| {
            Change::of_items(a, b, |t| &t.id, track_change)
        })
    };
    let markers_change = listed_vec(markers.0, markers.1, |a, b| {
        Change::of_items(
            a,
            b,
            |k| &k.id,
            |a, b| moved_only(a, b, |k| &mut k.at, "at"),
        )
    });
    let subtitles_change = subtitles.and_then(|(a, b)| {
        listed(a, b, |a, b| {
            Change::of_items(a, b, |s| &s.id, subtitle_track_change)
        })
    });
    let lists = [
        ("tracks", tracks_change),
        ("markers", markers_change),
        ("subtitles", subtitles_change),
    ];
    joined(rest, lists)
}

fn timeline_change(a: &mut Timeline, b: &mut Timeline) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers, mut subtitles) = (
        (take(&mut a.tracks), take(&mut b.tracks)),
        (take(&mut a.markers), take(&mut b.markers)),
        (take(&mut a.subtitles), take(&mut b.subtitles)),
    );
    let rest = leaf(a, b);
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        Some((&mut subtitles.0, &mut subtitles.1)),
        rest,
        false,
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
    (a.subtitles, b.subtitles) = subtitles;
    out
}

fn compound_change(a: &mut Compound, b: &mut Compound) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers) = (
        (take(&mut a.tracks), take(&mut b.tracks)),
        (take(&mut a.markers), take(&mut b.markers)),
    );
    let rest = leaf(a, b);
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        None,
        rest,
        true,
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
    out
}

fn track_change(a: &mut Track, b: &mut Track) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut clips, mut transitions) = (
        (take(&mut a.clips), take(&mut b.clips)),
        (take(&mut a.transitions), take(&mut b.transitions)),
    );
    let rest = leaf(a, b);
    let transitions_change = listed_vec(&mut transitions.0, &mut transitions.1, |a, b| {
        Change::of_items(a, b, |x| &x.id, leaf)
    });
    let lists = [
        (
            "clips",
            diff_vec(&mut clips.0, &mut clips.1, |a, b| {
                Change::of_items(a, b, |c| &c.id, clip_change)
            }),
        ),
        ("transitions", transitions_change),
    ];
    (a.clips, b.clips) = clips;
    (a.transitions, b.transitions) = transitions;
    joined(rest, lists)
}

fn subtitle_track_change(a: &mut SubtitleTrack, b: &mut SubtitleTrack) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let mut cues = (take(&mut a.cues), take(&mut b.cues));
    let rest = leaf(a, b);
    let lists = [(
        "cues",
        diff_vec(&mut cues.0, &mut cues.1, |a, b| {
            Change::of_items(
                a,
                b,
                |c| &c.id,
                |a, b| moved_only(a, b, |c| &mut c.start, "start"),
            )
        }),
    )];
    (a.cues, b.cues) = cues;
    joined(rest, lists)
}

pub type Chain = Vec<(usize, Vec<Entry>)>;

pub(crate) fn climb(
    chain: &[(usize, Vec<Entry>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
) -> Result<usize> {
    climb_with_pg(chain, project, last, moved, None)
}

fn climb_with_pg(
    chain: &[(usize, Vec<Entry>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
    mut pg_ops: Option<&mut Vec<(crate::model::PowerGradesDelta, bool)>>,
) -> Result<usize> {
    let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
    let mut at = chain.first().map_or(0, |c| c.0);
    let mut placed: &[Entry] = &[];
    for (k, (inner, entries)) in chain.iter().enumerate() {
        if k > 0 {
            for e in placed[*inner..].iter().rev() {
                undo_step(project, &e.change, false).map_err(fits)?;
                if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                    dst.push(((**pg).clone(), false));
                }
            }
            if placed.len() > *inner {
                moved.push(Moved::Undo((placed.len() - inner) as u32));
            }
            at += inner;
        }
        let take = match k + 1 == chain.len() {
            true => last.min(entries.len()),
            false => entries.len(),
        };
        for e in &entries[..take] {
            undo_step(project, &e.change, true).map_err(fits)?;
            if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                dst.push(((**pg).clone(), true));
            }
        }
        moved.extend(
            entries[..take]
                .iter()
                .map(|e| Moved::Step(Box::new(e.clone()))),
        );
        placed = &entries[..take];
    }
    Ok(at + placed.len())
}

fn undo_step(p: &mut Project, change: &Change, forward: bool) -> std::result::Result<(), String> {
    use crate::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return apply_json(p, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["media", "timelines", "compounds"]);
    let (mut timelines, mut compounds) = p.take_sheets();
    let mut stepped = Ok(());
    if !rest.is_empty() {
        let kept_media = std::mem::take(&mut p.media);
        let kept_stills = (!rest.contains_key("stills")).then(|| std::mem::take(&mut p.stills));
        let kept_shared =
            (!rest.contains_key("shared_nodes")).then(|| std::mem::take(&mut p.shared_nodes));
        let kept_memories =
            (!rest.contains_key("memories")).then(|| std::mem::take(&mut p.memories));
        let kept_color_groups =
            (!rest.contains_key("color_groups")).then(|| std::mem::take(&mut p.color_groups));
        let kept_groups = (!rest.contains_key("groups")).then(|| std::mem::take(&mut p.groups));
        let kept_queue = (!rest.contains_key("queue")).then(|| std::mem::take(&mut p.queue));
        stepped = apply_json(p, &Change::Fields(rest), forward);
        p.media = kept_media;
        if let Some(v) = kept_stills {
            p.stills = v;
        }
        if let Some(v) = kept_shared {
            p.shared_nodes = v;
        }
        if let Some(v) = kept_memories {
            p.memories = v;
        }
        if let Some(v) = kept_color_groups {
            p.color_groups = v;
        }
        if let Some(v) = kept_groups {
            p.groups = v;
        }
        if let Some(v) = kept_queue {
            p.queue = v;
        }
    }
    for (name, c) in lists {
        if stepped.is_err() {
            break;
        }
        stepped = match name {
            "media" => c.apply_to_items(&mut p.media, forward, |m| &m.id, apply_json, shift_json),
            "timelines" => c.apply_to_items(
                &mut timelines,
                forward,
                |t| &t.id,
                timeline_step,
                shift_json,
            ),
            _ => c.apply_to_items(
                &mut compounds,
                forward,
                |k| &k.id,
                compound_step,
                shift_json,
            ),
        };
    }
    p.put_sheets(timelines, compounds);
    ops::nested::synced(p);
    stepped
}

fn tracks_markers_step(
    tracks: &mut SharedVec<Track>,
    markers: &mut Vec<Marker>,
    mut subtitles: Option<&mut SharedVec<SubtitleTrack>>,
    lists: &[(&str, &Change)],
    forward: bool,
) -> std::result::Result<(), String> {
    use crate::change::{apply_json, shift_json};
    for &(name, c) in lists {
        match name {
            "tracks" => c.apply_to_items(tracks, forward, |t| &t.id, track_step, shift_json)?,
            "subtitles" => {
                if let Some(subs) = subtitles.as_deref_mut() {
                    c.apply_to_items(subs, forward, |s| &s.id, subtitle_track_step, shift_json)?;
                }
            }
            _ => c.apply_to_items(
                markers,
                forward,
                |k| &k.id,
                apply_json,
                |k, field, by| {
                    match field {
                        "at" => {
                            k.at =
                                k.at.checked_add(by)
                                    .ok_or(format!("at of {} goes out of range", k.id))?
                        }
                        _ => shift_json(k, field, by)?,
                    }
                    Ok(())
                },
            )?,
        }
    }
    Ok(())
}

fn timeline_step(
    t: &mut Timeline,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use crate::change::apply_json;
    let Change::Fields(fields) = change else {
        return apply_json(t, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["tracks", "markers", "subtitles"]);
    if !rest.is_empty() {
        use std::mem::take;
        let kept = (
            take(&mut t.tracks),
            take(&mut t.markers),
            take(&mut t.subtitles),
        );
        apply_json(t, &Change::Fields(rest), forward)?;
        (t.tracks, t.markers, t.subtitles) = kept;
    }
    tracks_markers_step(
        &mut t.tracks,
        &mut t.markers,
        Some(&mut t.subtitles),
        &lists,
        forward,
    )
}

fn compound_step(
    k: &mut Compound,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use crate::change::apply_json;
    let Change::Fields(fields) = change else {
        return apply_json(k, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["tracks", "markers"]);
    if !rest.is_empty() {
        use std::mem::take;
        let kept = (take(&mut k.tracks), take(&mut k.markers));
        apply_json(k, &Change::Fields(rest), forward)?;
        (k.tracks, k.markers) = kept;
    }
    tracks_markers_step(&mut k.tracks, &mut k.markers, None, &lists, forward)
}

fn subtitle_track_step(
    s: &mut SubtitleTrack,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use crate::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return apply_json(s, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["cues"]);
    if !rest.is_empty() {
        let kept = std::mem::take(&mut s.cues);
        apply_json(s, &Change::Fields(rest), forward)?;
        s.cues = kept;
    }
    for (_, c) in lists {
        c.apply_to_items(
            &mut s.cues,
            forward,
            |c| &c.id,
            apply_json,
            |c, field, by| {
                match field {
                    "start" => {
                        c.start = c
                            .start
                            .checked_add(by)
                            .ok_or(format!("start of {} goes out of range", c.id))?
                    }
                    _ => shift_json(c, field, by)?,
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

fn track_step(t: &mut Track, change: &Change, forward: bool) -> std::result::Result<(), String> {
    use crate::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return apply_json(t, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["clips", "transitions"]);
    if !rest.is_empty() {
        use std::mem::take;
        let kept = (take(&mut t.clips), take(&mut t.transitions));
        apply_json(t, &Change::Fields(rest), forward)?;
        (t.clips, t.transitions) = kept;
    }
    for (name, c) in lists {
        match name {
            "clips" => c.apply_to_items(
                &mut t.clips,
                forward,
                |c| &c.id,
                clip_step,
                |c, field, by| {
                    match field {
                        "start" => {
                            c.start = c
                                .start
                                .checked_add(by)
                                .ok_or(format!("start of {} goes out of range", c.id))?
                        }
                        _ => shift_json(c, field, by)?,
                    }
                    Ok(())
                },
            )?,
            _ => c.apply_to_items(
                &mut t.transitions,
                forward,
                |x| &x.id,
                apply_json,
                shift_json,
            )?,
        }
    }
    Ok(())
}

fn split_fields<'a>(
    fields: &'a std::collections::BTreeMap<String, Change>,
    lists: &[&'a str],
) -> (
    Vec<(&'a str, &'a Change)>,
    std::collections::BTreeMap<String, Change>,
) {
    let mut named = Vec::new();
    let mut rest = std::collections::BTreeMap::new();
    for (k, c) in fields {
        match lists.iter().find(|l| **l == k.as_str()) {
            Some(l) => named.push((*l, c)),
            None => {
                rest.insert(k.clone(), c.clone());
            }
        }
    }
    (named, rest)
}

fn clip_change(a: &mut Clip, b: &mut Clip) -> Option<Change> {
    if a == b {
        return None;
    }
    let same_pic = match (&a.picture, &b.picture) {
        (None, None) => true,
        (Some(pa), Some(pb)) => Shared::ptr_eq(pa, pb) || pa == pb,
        _ => false,
    };
    if same_pic {
        let pa = a.picture.take();
        let pb = b.picture.take();
        let out = moved_only(a, b, |c| &mut c.start, "start");
        a.picture = pa;
        b.picture = pb;
        return out;
    }
    moved_only(a, b, |c| &mut c.start, "start")
}

fn clip_step(c: &mut Clip, change: &Change, forward: bool) -> std::result::Result<(), String> {
    if let Change::Fields(fields) = change
        && !fields.contains_key("picture")
    {
        let pic = c.picture.take();
        let out = crate::change::apply_json(c, change, forward);
        c.picture = pic;
        return out;
    }
    crate::change::apply_json(c, change, forward)
}

fn moved_only<T: serde::Serialize + PartialEq>(
    a: &mut T,
    b: &mut T,
    at: impl Fn(&mut T) -> &mut i64,
    field: &str,
) -> Option<Change> {
    let (was, is) = (*at(a), *at(b));
    if was != is {
        *at(a) = is;
        let only = a == b;
        *at(a) = was;
        if only {
            let set = Change::Set {
                before: Some(was.into()),
                after: Some(is.into()),
            };
            return Some(Change::Fields([(field.to_string(), set)].into()));
        }
    }
    leaf(a, b)
}

fn leaf<T: serde::Serialize + PartialEq>(a: &mut T, b: &mut T) -> Option<Change> {
    if a == b {
        return None;
    }
    Change::between(&to_value(&*a), &to_value(&*b))
}

fn joined<const N: usize>(
    rest: Option<Change>,
    lists: [(&str, Option<Change>); N],
) -> Option<Change> {
    let mut fields = match rest {
        Some(Change::Fields(fields)) => fields,
        None => Default::default(),
        Some(_) => unreachable!("an object's change is its fields'"),
    };
    for (name, change) in lists {
        if let Some(c) = change {
            fields.insert(name.to_string(), c);
        }
    }
    (!fields.is_empty()).then_some(Change::Fields(fields))
}

fn to_value<T: serde::Serialize + ?Sized>(x: &T) -> Value {
    serde_json::to_value(x).expect("a project is JSON")
}

fn label_of(request: &Request, project: &Project, playhead: Option<i64>) -> String {
    let json = serde_json::to_value(request).unwrap_or_default();
    let method = json["method"]
        .as_str()
        .map_or_else(|| request.method(), String::from);
    crate::describe::describe_at(&method, &json["params"], Some(project), playhead)
}

fn diff(before: &Project, after: &Project) -> Changes {
    #[derive(PartialEq)]
    enum Named<'a> {
        Media(&'a Media),
        Clip(&'a str, &'a Clip),
        Marker(&'a crate::model::Marker),
        Cue(&'a str, &'a crate::model::Cue),
        Group(&'a crate::model::SyncGroup),
        Still(&'a crate::model::Still),
        Album(&'a crate::model::Album),
        ColorGroup(&'a crate::model::ColorGroup),
        Timeline(
            &'a str,
            &'a str,
            i64,
            Option<crate::model::TimelineSettings>,
            Option<&'a crate::model::Grade>,
        ),
    }
    struct DiffSkip<'a> {
        sheet: bool,
        media: bool,
        groups: bool,
        stills: bool,
        color_groups: bool,
        timelines: bool,
        markers: bool,
        tracks: HashSet<&'a str>,
        subs: HashSet<&'a str>,
    }
    fn index<'a>(p: &'a Project, skip: &DiffSkip<'_>) -> HashMap<&'a str, Named<'a>> {
        let mut m = HashMap::new();
        if !skip.media {
            for media in &p.media {
                m.insert(media.id.as_str(), Named::Media(media));
            }
        }
        if !skip.groups {
            for g in &p.groups {
                m.insert(g.id.as_str(), Named::Group(g));
            }
        }
        if !skip.stills {
            for s in &p.stills {
                m.insert(s.id.as_str(), Named::Still(s));
            }
            for a in &p.albums {
                m.insert(a.id.as_str(), Named::Album(a));
            }
        }
        if !skip.color_groups {
            for g in &p.color_groups {
                m.insert(g.id.as_str(), Named::ColorGroup(g));
            }
        }
        if !skip.timelines {
            for t in &p.timelines {
                m.insert(
                    t.id.as_str(),
                    Named::Timeline(&t.name, &t.bin, t.start_tc, t.own, t.grade.as_ref()),
                );
            }
        }
        if !skip.sheet {
            return m;
        }
        for t in &p.tracks {
            if skip.tracks.contains(t.id.as_str()) {
                continue;
            }
            for c in &t.clips {
                m.insert(c.id.as_str(), Named::Clip(&t.id, c));
            }
        }
        if !skip.markers {
            for k in &p.markers {
                m.insert(k.id.as_str(), Named::Marker(k));
            }
        }
        for t in &p.subtitles {
            if skip.subs.contains(t.id.as_str()) {
                continue;
            }
            for c in &t.cues {
                m.insert(c.id.as_str(), Named::Cue(&t.id, c));
            }
        }
        m
    }
    let same = before.sheet_key() == after.sheet_key();
    let mut skip_tracks = HashSet::new();
    let mut skip_subs = HashSet::new();
    if same {
        if SharedVec::ptr_eq(&before.tracks, &after.tracks) {
            for t in &before.tracks {
                skip_tracks.insert(t.id.as_str());
            }
        } else {
            for bt in &before.tracks {
                if after
                    .tracks
                    .iter()
                    .find(|at| at.id == bt.id)
                    .is_some_and(|at| SharedVec::ptr_eq(&bt.clips, &at.clips))
                {
                    skip_tracks.insert(bt.id.as_str());
                }
            }
        }
        if SharedVec::ptr_eq(&before.subtitles, &after.subtitles) {
            for s in &before.subtitles {
                skip_subs.insert(s.id.as_str());
            }
        } else {
            for bs in &before.subtitles {
                if after
                    .subtitles
                    .iter()
                    .find(|as_| as_.id == bs.id)
                    .is_some_and(|as_| SharedVec::ptr_eq(&bs.cues, &as_.cues))
                {
                    skip_subs.insert(bs.id.as_str());
                }
            }
        }
    }
    let skip = DiffSkip {
        sheet: same,
        media: SharedVec::ptr_eq(&before.media, &after.media),
        groups: before.groups == after.groups,
        stills: before.stills == after.stills && before.albums == after.albums,
        color_groups: before.color_groups == after.color_groups,
        timelines: SharedVec::ptr_eq(&before.timelines, &after.timelines),
        markers: before.markers == after.markers,
        tracks: skip_tracks,
        subs: skip_subs,
    };
    let (a, b) = (index(before, &skip), index(after, &skip));
    let mut c = Changes::default();
    for (id, v) in &b {
        match a.get(id) {
            None => c.created.push(id.to_string()),
            Some(old) if old != v => c.modified.push(id.to_string()),
            _ => {}
        }
    }
    for id in a.keys() {
        if !b.contains_key(id) {
            c.deleted.push(id.to_string());
        }
    }
    let key = |s: &String| (s.chars().next(), s[1..].parse::<u64>().unwrap_or(0));
    c.created.sort_by_key(key);
    c.modified.sort_by_key(key);
    c.deleted.sort_by_key(key);
    c
}

fn transcribed_range(
    p: &Project,
    range: Option<&crate::time::RangeSpec>,
    playhead: Option<i64>,
) -> Result<(i64, i64)> {
    let (a, b) = match range {
        Some(r) => ctx(p, playhead).range(r)?,
        None => match (p.marks.mark_in, p.marks.mark_out) {
            (Some(a), Some(b)) => (a, b),
            _ => (0, p.end()),
        },
    };
    if b <= a {
        return Err(Error::invalid("nothing to transcribe: the range is empty"));
    }
    Ok((a, b))
}

fn heard_tracks(p: &Project, tracks: Option<&[String]>) -> Result<Vec<String>> {
    let Some(list) = tracks else {
        let solo = p.any_solo();
        return Ok(p
            .tracks
            .iter()
            .filter(|t| p.audible(t, solo))
            .map(|t| t.id.clone())
            .collect());
    };
    if list.is_empty() {
        return Err(Error::usage("tracks: name at least one track to hear"));
    }
    if let Some(id) = list.iter().find(|id| p.track(id).is_none()) {
        return Err(Error::not_found(format!("tracks: no track {id}")));
    }
    Ok(p.tracks
        .iter()
        .filter(|t| list.contains(&t.id))
        .map(|t| t.id.clone())
        .collect())
}

fn sounding(p: &Project, heard: &[String]) -> Vec<String> {
    p.tracks
        .iter()
        .filter(|t| heard.contains(&t.id) && t.clips.iter().any(|c| c.audio.is_some()))
        .map(|t| t.id.clone())
        .collect()
}

pub(crate) fn sound_plan(p: &Project, a: i64, b: i64, heard: &[String]) -> Result<RenderPlan> {
    let mut q = p.clone();
    q.settings.sample_rate = transcript::RATE;
    q.settings.channels = 1;
    if let Some(t) = q.timeline_mut() {
        t.buses = None;
        t.monitor = None;
        for v in &mut t.vcas {
            (v.muted, v.solo) = (false, false);
        }
    }
    for t in &mut q.tracks {
        t.muted = !heard.contains(&t.id);
        t.solo = false;
        t.outputs = vec![crate::model::FIRST_BUS.to_string()];
    }
    crate::render::flatten(&q, a, b)
}

fn hearing(hear: Option<HearFrom>, asked: &transcript::Asked) -> Result<HearFrom> {
    let can = asked.model_file.is_none() && asked.model.times_words();
    match hear {
        Some(HearFrom::Media) if !can => Err(Error::invalid(
            "hear: media keeps each file's words with their times, which only parakeet-ultra \
             gives: use it without a model_file, or hear the mix (hear: mix)",
        )),
        Some(h) => Ok(h),
        None if can => Ok(HearFrom::Media),
        None => Ok(HearFrom::Mix),
    }
}

fn reuse(from: HearFrom) -> Reuse {
    match from {
        HearFrom::Transcript => Reuse::Any,
        _ => Reuse::MadeOrHeard,
    }
}

fn sound_secs(m: &Media, stream: u32) -> f64 {
    match m.info.audio.iter().find(|a| a.index == stream) {
        Some(a) if a.duration > 0.0 => a.duration,
        _ => m.info.duration,
    }
}

fn file_count(n: usize) -> String {
    match n {
        1 => "1 file".into(),
        n => format!("{n} files"),
    }
}

fn upload_check(asked: &transcript::Asked, sent: &[(f64, u16)], what: &str) -> Result<()> {
    if !asked.model.paid() || asked.send {
        return Ok(());
    }
    let secs = sent.iter().map(|&(s, _)| s).sum();
    let mb: f64 = sent.iter().map(|&(s, c)| transcript::upload_mb(s, c)).sum();
    Err(Error::new(
        crate::error::ErrorCode::Dependency,
        format!(
            "{what} would be sent to {}: {} of audio, about {:.0} MB, {} at ${:.2} an hour. \
             Pass send (--send) to upload it",
            asked.model.company(),
            crate::subtitles::clock(secs, '.'),
            mb.ceil(),
            transcript::dollars(transcript::cost(asked.model, secs)),
            asked.model.dollars_per_hour()
        ),
    ))
}

fn device_json(s: &Speech) -> Value {
    match s.device.is_empty() {
        true => Value::Null,
        false => json!(s.device),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Reuse {
    Any,
    Made,
    MadeOrHeard,
}

#[derive(Clone)]
struct Placed {
    track: usize,
    clip: String,
    start: i64,
    end: i64,
    word: transcript::Word,
    language: Option<String>,
    person: Option<String>,
}

fn clip_speech(
    p: &Project,
    env: &dyn Env,
    (a, b): (i64, i64),
    heard: &[String],
    asked: &transcript::Asked,
    use_kept: Reuse,
    mut speakers_out: Option<&mut crate::model::Speakers>,
) -> Result<(Speech, Vec<Value>, Vec<String>)> {
    let fps = p.fps();
    let mut speech = Speech {
        model: asked.model_name(),
        device: String::new(),
        language: asked.language.clone().filter(|_| use_kept != Reuse::Any),
        timing: transcript::Timing::Words,
        pieces: 0,
        longest_piece: 0.0,
        said: Vec::new(),
        warnings: Vec::new(),
        found: asked.find.unwrap_or_default(),
        sound_db: asked.level(),
        speakers: None,
        speakers_by: None,
        signatures: Default::default(),
        notes: Vec::new(),
    };
    let mut clips = Vec::new();
    for (track, t) in p.tracks.iter().enumerate() {
        if !heard.contains(&t.id) {
            continue;
        }
        for c in &t.clips {
            let Some(sound) = &c.audio else {
                continue;
            };
            let (from, to) = (c.start, c.end());
            if !c.enabled || sound.muted || to <= a || from >= b {
                continue;
            }
            if c.is_block() {
                speech.warnings.push(format!(
                    "{}: a compound clip's sound is heard only in the mix (hear: mix)",
                    c.id
                ));
                continue;
            }
            let m = p
                .media(&c.media)
                .ok_or_else(|| Error::not_found(format!("no media {}", c.media)))?;
            clips.push((track, c, m, sound.stream, (from, to)));
        }
    }
    let mut files: Vec<(&Media, u32)> = Vec::new();
    for &(_, _, m, stream, _) in &clips {
        if !files.iter().any(|(f, s)| f.id == m.id && *s == stream) {
            files.push((m, stream));
        }
    }
    let mut kept: Vec<Option<Arc<Speech>>> = files
        .iter()
        .map(|(m, s)| match use_kept {
            Reuse::Any => Ok(transcripts::read(env, m, *s)?.map(|c| c.speech)),
            _ => transcripts::made(env, m, *s, asked),
        })
        .collect::<Result<_>>()?;
    if use_kept == Reuse::Any
        && let Some(i) = kept.iter().position(Option::is_none)
        && !(asked.model_file.is_none() && asked.model.times_words())
    {
        return Err(Error::invalid(format!(
            "{} has no transcript yet, and hear: transcript transcribes it with a model that \
             times each word: parakeet-ultra, xai or google, without a model_file",
            files[i].0.name
        )));
    }
    if use_kept != Reuse::Made && kept.iter().any(Option::is_none) {
        if use_kept == Reuse::MadeOrHeard && asked.model.paid() && asked.speakers {
            kept.iter_mut().for_each(|k| *k = None);
        }
        let missing: Vec<usize> = (0..files.len()).filter(|&i| kept[i].is_none()).collect();
        let channels = missing
            .iter()
            .map(|&i| {
                transcript::channels_of(asked.model, asked.xai.as_ref(), files[i].0, files[i].1)
                    .map_err(Error::invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let sent: Vec<(f64, u16)> = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| (sound_secs(files[i].0, files[i].1), c))
            .collect();
        upload_check(asked, &sent, &file_count(missing.len()))?;
        let plans = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| media_sound_plan(p, files[i].0, files[i].1, c))
            .collect::<Result<Vec<_>>>()?;
        let asking: Vec<_> = missing
            .iter()
            .zip(&plans)
            .map(|(&i, plan)| (files[i].0, files[i].1, plan))
            .collect();
        for (&i, s) in missing.iter().zip(env.transcribe_files(&asking, asked)?) {
            kept[i] = Some(s);
        }
    }
    if asked.speakers
        && let Some(sp) = speakers_out.as_deref_mut()
    {
        let targets: std::collections::BTreeSet<String> =
            files.iter().map(|(m, _)| m.id.clone()).collect();
        let opts = MatchOptions {
            target: Some(&targets),
            threshold: crate::voices::MATCH_THRESHOLD,
            known: true,
            clips: true,
            replace: false,
            download: asked.download,
        };
        if let Err(e) = match_project_voices(p, sp, env, &opts) {
            speech
                .warnings
                .push(format!("voice matching skipped: {}", e.message));
        }
    }
    let resolved_speakers = speakers_out.as_deref().unwrap_or(&p.speakers);
    let mut media = Vec::new();
    let mut devices: Vec<String> = Vec::new();
    let mut models: Vec<String> = Vec::new();
    let mut tellers: Vec<String> = Vec::new();
    for ((m, stream), s) in files.iter().zip(&kept) {
        let Some(s) = s else { continue };
        if !s.device.is_empty() && !devices.contains(&s.device) {
            devices.push(s.device.clone());
        }
        if !models.contains(&s.model) {
            models.push(s.model.clone());
        }
        if let Some(by) = &s.speakers_by
            && !tellers.contains(by)
        {
            tellers.push(by.clone());
        }
        speech.pieces += s.pieces;
        speech.longest_piece = speech.longest_piece.max(s.longest_piece);
        speech
            .warnings
            .extend(s.warnings.iter().map(|w| format!("{}: {w}", m.name)));
        for n in &s.notes {
            if !speech.notes.contains(n) {
                speech.notes.push(n.clone());
            }
        }
        let mut entry = json!({
            "media": m.id,
            "stream": stream,
            "model": s.model,
            "device": s.device,
            "language": s.language,
            "words": transcript::spoken(s).map_or(0, |w| w.len()),
        });
        if let Some(by) = &s.speakers_by {
            entry["speakers_by"] = json!(by);
        }
        media.push(entry);
    }
    let mut placed = Vec::new();
    for (track, c, m, stream, (from, to)) in clips {
        let at = files.iter().position(|(f, s)| f.id == m.id && *s == stream);
        let Some(said) = at.and_then(|i| kept[i].as_ref()) else {
            continue;
        };
        let timed = transcript::spoken(said).map_err(Error::invalid)?;
        let (_, origin) = p.media_origin(&c.media)?;
        let spans = Span::of_clip(c, origin, fps);
        let words = spans
            .iter()
            .flat_map(|span| analysis::words_between(span, (from, to), &timed, m.skipped()));
        for (i, start, end) in words {
            let middle = (start + end) / 2;
            if (a..b).contains(&middle) {
                let w = &timed[i];
                let person = resolved_speakers.word(&m.id, stream, said.speakers.as_deref(), w);
                placed.push(Placed {
                    track,
                    clip: c.id.clone(),
                    start,
                    end,
                    word: w.clone(),
                    language: said.language.clone(),
                    person,
                });
            }
        }
    }
    speech.device = devices.join(", ");
    if use_kept == Reuse::Any {
        speech.model = models.join(", ");
    }
    speech.speakers_by = (!tellers.is_empty()).then(|| tellers.join(", "));
    let chosen = first_heard(placed);
    if speech.language.is_none() {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for w in &chosen {
            if let Some(l) = &w.language {
                *counts.entry(l).or_default() += 1;
            }
        }
        speech.language = counts
            .into_iter()
            .max_by_key(|(l, n)| (*n, *l))
            .map(|(l, _)| l.to_string());
    }
    let rate = fps.as_f64();
    let mut people: Vec<String> = Vec::new();
    let words: Vec<transcript::Word> = chosen
        .iter()
        .enumerate()
        .map(|(i, w)| transcript::Word {
            start: (w.start - a) as f64 / rate,
            end: (w.end - a) as f64 / rate,
            text: w.word.text.clone(),
            joined: w.word.joined && i > 0 && chosen[i - 1].clip == w.clip,
            speaker: w.person.as_ref().map(|k| {
                let n = people.iter().position(|o| o == k).unwrap_or_else(|| {
                    people.push(k.clone());
                    people.len() - 1
                });
                n as u32 + 1
            }),
        })
        .collect();
    if !people.is_empty() {
        speech.speakers = Some("timeline".into());
    }
    if let Some((start, end)) = words
        .first()
        .zip(words.last())
        .map(|(f, l)| (f.start, l.end))
    {
        speech.said.push(transcript::Said {
            start,
            end,
            text: String::new(),
            words,
            speech: Vec::new(),
        });
    }
    Ok((speech, media, people))
}

fn first_heard(mut placed: Vec<Placed>) -> Vec<Placed> {
    placed.sort_by_key(|w| (w.track, w.start));
    let mut chosen: Vec<Placed> = Vec::new();
    for track in placed.chunk_by(|x, y| x.track == y.track) {
        let longest = chosen.iter().map(|k| k.end - k.start).max().unwrap_or(0);
        let fresh: Vec<Placed> = track
            .iter()
            .filter(|w| {
                let before = chosen.partition_point(|k| k.start < w.end);
                !chosen[..before]
                    .iter()
                    .rev()
                    .take_while(|k| k.start + longest > w.start)
                    .any(|k| k.end > w.start && transcript::same_word(&k.word.text, &w.word.text))
            })
            .cloned()
            .collect();
        chosen.extend(fresh);
        chosen.sort_by_key(|w| w.start);
    }
    chosen
}

fn media_sound_plan(p: &Project, m: &Media, stream: u32, channels: u16) -> Result<RenderPlan> {
    let mut q = p.clone();
    q.settings.sample_rate = transcript::RATE;
    q.settings.channels = channels;
    let (mut plan, _) = crate::render::tape(&q, std::slice::from_ref(&m.id))?;
    for piece in plan.audio.iter_mut().flatten() {
        if let crate::render::AudioPiece::Source { stream: s, .. } = piece {
            *s = stream;
        }
    }
    Ok(plan)
}

const QUIET_REACH: f64 = 0.12;

fn quiet_edges(p: &Project, env: &dyn Env, spans: &[(i64, i64)]) -> Result<Vec<(i64, i64)>> {
    let fps = p.fps();
    let reach = ((fps.as_f64() * QUIET_REACH).round() as i64).max(1);
    let solo = p.any_solo();
    let mut sources = Vec::new();
    let mut known: Vec<(i64, i64)> = Vec::new();
    for t in p.tracks.iter().filter(|t| p.audible(t, solo)) {
        for c in &t.clips {
            let Some(a) = &c.audio else { continue };
            let near = spans
                .iter()
                .any(|&(s, e)| c.start <= e + reach && c.end() >= s - reach);
            if c.is_block() || !near {
                continue;
            }
            let m = p
                .media(&c.media)
                .ok_or_else(|| Error::not_found(format!("no media {}", c.media)))?;
            let (_, origin) = p.media_origin(&c.media)?;
            let spans = Span::of_clip(c, origin, fps);
            if let Some(chosen) = transcripts::read(env, m, a.stream)?
                && let Ok(timed) = transcript::spoken(&chosen.speech)
            {
                known.extend(
                    spans
                        .iter()
                        .flat_map(|span| analysis::words_in(span, &timed, m.skipped()))
                        .map(|(_, a, b)| (a, b)),
                );
            }
            let levels = env.audio_levels(m, a.stream)?;
            sources.extend(spans.into_iter().map(|span| {
                let key = c.content_at(span.start);
                (span, levels.clone(), a, key)
            }));
        }
    }
    let heard: Vec<analysis::Heard> = sources
        .iter()
        .map(|(span, levels, a, key)| analysis::Heard {
            span,
            levels,
            gain: crate::keyframes::Gain::of(a, 0.0, span.origin, fps.as_f64()).retimed(
                &span.pace,
                span.source_in,
                *key,
            ),
        })
        .collect();
    Ok(spans
        .iter()
        .map(|&(s, e)| {
            let inside = known.iter().filter(|w| s <= w.0 && w.1 <= e);
            let first = inside
                .clone()
                .map(|w| w.0 - s + (w.1 - w.0) / 3)
                .min()
                .unwrap_or(0);
            let last = inside.map(|w| e - w.1 + (w.1 - w.0) / 3).min().unwrap_or(0);
            let before = known.iter().filter(|w| w.1 <= s).map(|w| w.1).max();
            let after = known.iter().filter(|w| w.0 >= e).map(|w| w.0).min();
            let from = before.map_or(s, |end| end.max(s - reach)).max(0);
            let to = after.map_or(e, |start| start.min(e + reach));
            let a = analysis::quietest(&heard, s, from..=(s + first).min(e - 1));
            let b = analysis::quietest(&heard, e, (e - last).max(a + 1)..=to.max(a + 1));
            (a, b)
        })
        .collect())
}

fn filler_language(asked: &Option<String>, speech: &Speech) -> Option<String> {
    asked.clone().or_else(|| speech.language.clone())
}

fn filler_words(p: &Project, env: &dyn Env, language: Option<&str>) -> (Vec<String>, &'static str) {
    let Some(language) = language.and_then(|l| l.split('-').next()) else {
        return (Vec::new(), "built_in");
    };
    if let Some(words) = p.settings.fillers.get(language) {
        return (words.clone(), "project");
    }
    if let Some(words) = env.fillers(language) {
        return (words, "preferences");
    }
    (transcript::built_in_fillers(language), "built_in")
}

fn word_json(w: &transcript::Word, start: i64, end: i64, fillers: &[String]) -> Value {
    let mut v = json!({ "text": w.text, "start": start, "end": end, "joined": w.joined });
    if transcript::is_filler(&w.text, fillers) {
        v["filler"] = json!(true);
    }
    v
}

fn transcript_json(stream: u32, s: &Speech) -> Value {
    let mut v = json!({
        "stream": stream,
        "model": s.model,
        "language": s.language,
        "timing": s.timing,
        "find": s.found,
        "words": s.said.iter().map(|x| transcript::words(x).len()).sum::<usize>(),
    });
    if let Some(by) = &s.speakers_by {
        v["speakers_by"] = json!(by);
    }
    v
}

fn pool_item<'a>(p: &'a Project, media: &str) -> Result<&'a Media> {
    p.pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))
}

fn pool_item_mut<'a>(p: &'a mut Project, media: &str) -> Result<&'a mut Media> {
    p.media
        .iter_mut()
        .find(|m| m.id == media && !m.removed)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))
}

fn known_transcript<'a>(
    kept: &'a [transcripts::Kept],
    media: &str,
    key: &str,
) -> Result<&'a transcripts::Kept> {
    kept.iter().find(|k| k.key == key).ok_or_else(|| {
        Error::not_found(format!(
            "{media} has no transcript {key}: media.transcripts.list lists them"
        ))
    })
}

fn kept_json(stream: u32, kept: &[transcripts::Kept], main: &str) -> Vec<Value> {
    kept.iter()
        .map(|k| {
            let mut v = transcript_json(stream, &k.speech);
            v["key"] = json!(k.key);
            v["label"] = json!(transcripts::label(&k.speech));
            v["made"] = json!(k.made);
            v["main"] = json!(k.key == main);
            v
        })
        .collect()
}

fn differences_json(
    words: &[transcript::Word],
    kept: &[transcripts::Kept],
    placed: &[(usize, i64, i64)],
) -> Vec<Value> {
    let at: HashMap<usize, usize> = placed
        .iter()
        .enumerate()
        .map(|(k, &(i, _, _))| (i, k))
        .collect();
    let others: Vec<&transcripts::Kept> = kept.iter().collect();
    transcripts::differences(words, &others)
        .into_iter()
        .filter_map(|d| {
            let (first, last) = (at.get(&d.first)?, at.get(&d.last)?);
            let options: Vec<Value> = d
                .options
                .iter()
                .map(|o| json!({ "transcripts": o.keys, "text": transcripts::text(&o.words) }))
                .collect();
            Some(json!({
                "words": [first, last],
                "start": d.start,
                "end": d.end,
                "options": options,
            }))
        })
        .collect()
}

fn ctx(p: &Project, playhead: Option<i64>) -> TimeContext {
    p.time_context(playhead)
}

fn marks_json(marks: &Marks) -> Value {
    let mut v = json!({ "in": marks.mark_in, "out": marks.mark_out });
    if let Some(a) = marks.audio {
        v["audio"] = json!({ "in": a.mark_in, "out": a.mark_out });
    }
    v
}

pub fn mark_duration(
    d: &DurationSpec,
    c: &TimeContext,
    mark_in: Option<i64>,
    out: Option<i64>,
    marks: &Marks,
) -> Result<(Option<i64>, Option<i64>)> {
    if out.is_some() {
        return Err(Error::usage("give `out` or `duration`, not both"));
    }
    let shown = marks.mark_out.unwrap_or(c.end) - marks.mark_in.unwrap_or(0);
    let length = d.frames(c, shown)?;
    if length < 1 {
        return Err(Error::invalid(format!(
            "a duration of {length} frames: it must be at least one frame"
        )));
    }
    let start = mark_in.unwrap_or(0);
    Ok((Some(start), Some(start + length)))
}

fn resolve(p: &Project, t: &TimeSpec, playhead: Option<i64>) -> Result<i64> {
    Ok(ctx(p, playhead).resolve(t)?)
}

fn speed_at(
    p: &Project,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
    method: &str,
) -> Result<i64> {
    match at {
        Some(t) => resolve(p, t, playhead),
        None => playhead.ok_or_else(|| Error::usage(format!("{method} needs `at` (no playhead)"))),
    }
}

fn length(p: &Project, t: &TimeSpec) -> Result<i64> {
    Ok(ctx(p, None).duration(t)?)
}

fn comp_frame(p: &Project, id: &str, frame: Option<i64>, playhead: Option<i64>) -> Option<i64> {
    let c = p.clip(id)?;
    frame.or_else(|| Some(crate::composition::Frames::of(p, c).at(playhead?)))
}

pub fn resolve_clip(p: &Project, r: &ClipRef, playhead: Option<i64>) -> Result<String> {
    if let Some((track, at)) = r.split_once('@') {
        let t = p
            .track(track)
            .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
        let frame = resolve(p, &TimeSpec::parse(at)?, playhead)?;
        let ci = t
            .clip_at(frame)
            .ok_or_else(|| Error::not_found(format!("no clip on {track} at frame {frame}")))?;
        return Ok(t.clips[ci].id.clone());
    }
    p.clip(r)
        .map(|c| c.id.clone())
        .ok_or_else(|| Error::not_found(format!("no clip {r}")))
}

fn resolve_follow_set(
    p: &Project,
    s: &crate::request::PathFollowSet,
    playhead: Option<i64>,
) -> Result<ops::motion::PathFollowPatch> {
    let clip = s
        .clip
        .as_ref()
        .map(|c| resolve_clip(p, c, playhead))
        .transpose()?;
    let reference = s
        .reference
        .as_ref()
        .map(|o| o.as_ref().map(|t| resolve(p, t, playhead)).transpose())
        .transpose()?;
    Ok(ops::motion::PathFollowPatch {
        on: s.on,
        clip,
        node: s.node.clone(),
        pattern: s.pattern,
        position: s.position,
        scale: s.scale,
        rotation: s.rotation,
        relative: s.relative,
        offset: s.offset,
        reference,
    })
}

fn resolve_follow_opt(
    p: &Project,
    follow: &Option<Option<Box<crate::request::PathFollowSet>>>,
    playhead: Option<i64>,
) -> Result<Option<Option<ops::motion::PathFollowPatch>>> {
    follow
        .as_ref()
        .map(|o| {
            o.as_deref()
                .map(|s| resolve_follow_set(p, s, playhead))
                .transpose()
        })
        .transpose()
}

fn resolve_mask_set(
    p: &Project,
    m: &crate::request::EffectMaskSet,
    playhead: Option<i64>,
) -> Result<ops::motion::EffectMaskPatch> {
    let follow = resolve_follow_opt(p, &m.follow, playhead)?;
    Ok(ops::motion::EffectMaskPatch {
        on: m.on,
        shape: m.shape,
        center: m.center,
        size: m.size,
        points: m.points.clone(),
        rotation: m.rotation,
        soft: m.soft,
        invert: m.invert,
        follow,
    })
}

pub fn resolve_any_clip(p: &Project, r: &ClipRef, playhead: Option<i64>) -> Result<String> {
    if p.tracks.iter().any(|t| t.layer_of(r).is_some()) {
        return Ok(r.clone());
    }
    if let Some((track, at)) = r.split_once('@')
        && let Some(t) = p.track(track)
        && !t.layers.is_empty()
    {
        let frame = resolve(p, &TimeSpec::parse(at)?, playhead)?;
        let shown = ops::layers::showing(t);
        if let Some(&(k, ci, ..)) = shown.iter().find(|&&(_, _, a, b)| a <= frame && frame < b)
            && k > 0
        {
            return Ok(t.layers[k - 1][ci].id.clone());
        }
    }
    resolve_clip(p, r, playhead)
}

fn resolve_clips(p: &Project, refs: &[ClipRef], playhead: Option<i64>) -> Result<Vec<String>> {
    refs.iter().map(|r| resolve_clip(p, r, playhead)).collect()
}

fn flag_targets(
    p: &Project,
    media: Option<&OneOrMany<String>>,
    clips: Option<&OneOrMany<ClipRef>>,
    playhead: Option<i64>,
) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for id in media.map(OneOrMany::to_vec).unwrap_or_default() {
        ids.push(pool_item(p, &id)?.id.clone());
    }
    let refs = clips.map(OneOrMany::to_vec).unwrap_or_default();
    for id in resolve_clips(p, &refs, playhead)? {
        let c = p.clip(&id).expect("resolved");
        let m = (p.pooled(&c.media))
            .ok_or_else(|| Error::invalid(format!("{id} has no media to flag")))?;
        ids.push(m.id.clone());
    }
    if ids.is_empty() {
        return Err(Error::usage("give media or clips"));
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    Ok(ids)
}

fn layer_of(timeline: bool, layer: Option<usize>) -> Result<usize> {
    match (timeline, layer) {
        (true, Some(_)) => Err(Error::usage(
            "the timeline grade has no node stack layers: leave out `layer`",
        )),
        (_, layer) => Ok(layer.unwrap_or(1)),
    }
}

type GradeTarget = (bool, Option<usize>, Option<crate::request::GroupGrade>);

fn group_of((timeline, layer, group): GradeTarget) -> Result<Option<crate::request::GroupGrade>> {
    match (group, timeline, layer) {
        (Some(_), true, _) => Err(Error::usage("give `group` or `timeline`, not both")),
        (Some(_), _, Some(_)) => Err(Error::usage(
            "a group grade has no node stack layers: leave out `layer`",
        )),
        (group, ..) => Ok(group),
    }
}

fn gallery_targets(
    p: &Project,
    clips: Option<&OneOrMany<ClipRef>>,
    grade: crate::request::GradeLevel,
    (at, playhead): (Option<i64>, Option<i64>),
) -> Result<Vec<String>> {
    match (clips, grade) {
        (Some(refs), _) => resolve_clips(p, &refs.to_vec(), playhead),
        (None, crate::request::GradeLevel::Timeline) => Ok(Vec::new()),
        (None, _) => {
            let t = at.or(playhead);
            let t = t.ok_or_else(|| Error::usage("give `clips`: there is no playhead"))?;
            Ok(vec![ops::gallery::graded_clip(p, t)?])
        }
    }
}

fn gallery_keys(
    p: &Project,
    keyframes: Option<crate::model::ApplyKeys>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(crate::model::ApplyKeys, Option<i64>)> {
    let keys = keyframes.unwrap_or(p.settings.apply_keys);
    let at = match keys {
        crate::model::ApplyKeys::CurrentFrame => time_or_playhead(p, at, playhead)?,
        _ => None,
    };
    Ok((keys, at))
}

trait GradeRef {
    fn grade_ref(&self) -> (&Option<ClipRef>, GradeTarget);
}

macro_rules! impl_grade_ref {
    ($($ty:ty => |$s:ident| ($clip:expr, $tl:expr, $layer:expr, $group:expr)),+ $(,)?) => {
        $(
            impl GradeRef for $ty {
                fn grade_ref(&self) -> (&Option<ClipRef>, GradeTarget) {
                    let $s = self;
                    ($clip, ($tl, $layer, $group))
                }
            }
        )+
    };
}

impl_grade_ref! {
    crate::request::GradeTarget => |s| (&s.clip, s.timeline, s.layer, s.group),
    crate::request::GradeTimelineTarget => |s| (&s.clip, s.timeline, s.layer, None),
    crate::request::GradeKeysTarget => |s| (&s.clip, s.timeline, s.layer, None),
    crate::request::GradeClipTarget => |s| (&s.clip, false, s.layer, None),
    crate::request::GradeMaskTarget => |s| (&s.clip, false, s.layer, None),
    crate::request::GradeGroupTarget => |s| (&s.clip, false, s.layer, s.group),
}

fn target_of(
    p: &Project,
    target: &impl GradeRef,
    playhead: Option<i64>,
) -> Result<ops::grade::GradeOf> {
    let (clip, spec) = target.grade_ref();
    grade_of(p, clip, spec, playhead)
}

fn targets_of(
    p: &mut Project,
    target: &crate::request::GradeTargets,
    playhead: Option<i64>,
) -> Result<Vec<ops::grade::GradeOf>> {
    grades_of(
        p,
        &target.clips,
        (target.timeline, target.layer, target.group),
        playhead,
    )
}

fn parakeet_asked(
    language: Option<String>,
    download: bool,
    find: Option<FindSpeech>,
    sound_db: Option<f64>,
) -> transcript::Asked {
    crate::request::SpeechParams {
        model: Some(SpeechModel::ParakeetUltra),
        language,
        download,
        find,
        sound_db,
        ..Default::default()
    }
    .to_asked()
}

fn keys_sizing(
    p: &Project,
    target: &crate::request::GradeKeysTarget,
    node: Option<u32>,
    playhead: Option<i64>,
) -> Result<String> {
    sizing_clip(
        p,
        &target.clip,
        (target.timeline, target.layer, node, target.window),
        playhead,
    )
}

fn hear_speech(
    p: &Project,
    env: &dyn Env,
    span: (i64, i64),
    heard: &[String],
    asked: &transcript::Asked,
    hear: Option<HearFrom>,
) -> Result<(Arc<Speech>, Value, HearFrom)> {
    let from = hearing(hear, asked)?;
    let (speech, media) = match from {
        HearFrom::Media | HearFrom::Transcript => {
            let (s, media, _) = clip_speech(p, env, span, heard, asked, reuse(from), None)?;
            (Arc::new(s), json!(media))
        }
        HearFrom::Mix => (
            env.transcribe(&sound_plan(p, span.0, span.1, heard)?, asked)?,
            Value::Null,
        ),
    };
    Ok((speech, media, from))
}

fn keyframe_target(
    p: &Project,
    target: &crate::request::KeyframesPick,
    playhead: Option<i64>,
) -> Result<(Vec<String>, ops::keyframes::Pick)> {
    let ids = key_holders(p, &target.clips.to_vec(), playhead, target.param)?;
    let pick = key_pick(p, &target.frames, &target.at, playhead)?;
    Ok((ids, pick))
}

fn grades_of(
    p: &mut Project,
    clips: &Option<OneOrMany<ClipRef>>,
    (timeline, layer, group): GradeTarget,
    playhead: Option<i64>,
) -> Result<Vec<ops::grade::GradeOf>> {
    let group = group_of((timeline, layer, group))?;
    let layer = layer_of(timeline, layer)?;
    match (clips, timeline) {
        (Some(_), true) => Err(Error::usage("give `clips` or `timeline`, not both")),
        (None, false) => Err(Error::usage(
            "give `clips`, or `timeline` for the timeline grade",
        )),
        (None, true) => {
            need_timeline(p)?;
            Ok(vec![ops::grade::GradeOf::Timeline])
        }
        (Some(refs), false) => {
            let ids = resolve_clips(p, &refs.to_vec(), playhead)?;
            match group {
                Some(side) => ops::color_groups::grades_of(p, &ids, side),
                None => Ok(ids
                    .into_iter()
                    .map(|id| ops::grade::GradeOf::Clip(id, layer))
                    .collect()),
            }
        }
    }
}

fn time_or_playhead(
    p: &Project,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Option<i64>> {
    match at {
        Some(t) => resolve(p, t, playhead).map(Some),
        None => Ok(playhead),
    }
}

fn grade_of(
    p: &Project,
    clip: &Option<ClipRef>,
    (timeline, layer, group): GradeTarget,
    playhead: Option<i64>,
) -> Result<ops::grade::GradeOf> {
    let group = group_of((timeline, layer, group))?;
    let layer = layer_of(timeline, layer)?;
    match (clip, timeline) {
        (Some(_), true) => Err(Error::usage("give `clip` or `timeline`, not both")),
        (None, false) => Err(Error::usage(
            "give `clip`, or `timeline` for the timeline grade",
        )),
        (None, true) => Ok(ops::grade::GradeOf::Timeline),
        (Some(r), false) => {
            let id = resolve_clip(p, r, playhead)?;
            match group {
                Some(side) => ops::color_groups::grade_of(p, &id, side),
                None => Ok(ops::grade::GradeOf::Clip(id, layer)),
            }
        }
    }
}

type SizingTarget = (bool, Option<usize>, Option<u32>, Option<usize>);

fn sizing_clip(
    p: &Project,
    clip: &Option<ClipRef>,
    (timeline, layer, node, window): SizingTarget,
    playhead: Option<i64>,
) -> Result<String> {
    if timeline || layer.is_some() || node.is_some() || window.is_some() {
        return Err(Error::usage(
            "the Input Sizing takes no `timeline`, `layer`, `node` or `window`",
        ));
    }
    let Some(r) = clip else {
        return Err(Error::usage("give the `clip` of the Input Sizing"));
    };
    resolve_clip(p, r, playhead)
}

fn shaped_keys(
    p: &mut Project,
    id: String,
    keys: Option<&[crate::request::KeyPicks]>,
    shape: ops::keyframes::Shape,
) -> Result<Value> {
    if keys
        .into_iter()
        .flatten()
        .any(|k| k.param == crate::request::KeyParam::Speed)
    {
        return Err(Error::invalid("speed keyframes take no step or loop"));
    }
    let mut picks = ops::keyframes::chosen(p, &id, keys)?;
    if keys.is_none() {
        picks.retain(|(param, _)| ops::keyframes::takes_shape(*param));
    }
    ops::keyframes::shape(p, &id, &picks, shape)?;
    ops::keyframes::list(p, Some(std::slice::from_ref(&id)))
}

fn resolve_holder(p: &Project, r: &ClipRef, playhead: Option<i64>) -> Result<String> {
    let on_subtitles = r
        .split_once('@')
        .is_some_and(|(track, _)| p.subtitle_track(track).is_some());
    if on_subtitles || p.cue(r).is_some() {
        return resolve_cue(p, r, playhead);
    }
    resolve_clip(p, r, playhead)
}

fn key_holders(
    p: &Project,
    refs: &[ClipRef],
    playhead: Option<i64>,
    param: crate::request::KeyParam,
) -> Result<Vec<String>> {
    let ids = resolve_holders(p, refs, playhead)?;
    Ok(match param {
        crate::request::KeyParam::Volume | crate::request::KeyParam::Pan => {
            ops::linked::sounds(p, &ids)
        }
        _ => ids,
    })
}

fn audio_key_holders(
    p: &Project,
    refs: &[ClipRef],
    playhead: Option<i64>,
    at: i64,
) -> Result<Vec<String>> {
    if refs.is_empty() {
        let lowest = (p.tracks.iter())
            .filter(|t| t.has_sound())
            .filter_map(|t| Some((t.number(), &t.clips[t.clip_covering(at)?])))
            .filter(|(_, c)| c.audio.is_some())
            .min_by_key(|(n, _)| *n);
        return Ok(lowest.map(|(_, c)| c.id.clone()).into_iter().collect());
    }
    let ids = resolve_holders(p, refs, playhead)?;
    Ok(ids
        .into_iter()
        .filter(|id| p.clip(id).is_some_and(|c| c.audio.is_some()))
        .collect())
}

fn resolve_holders(p: &Project, refs: &[ClipRef], playhead: Option<i64>) -> Result<Vec<String>> {
    refs.iter()
        .map(|r| resolve_holder(p, r, playhead))
        .collect()
}

fn key_pick(
    p: &Project,
    frames: &Option<OneOrMany<i64>>,
    at: &Option<OneOrMany<TimeSpec>>,
    playhead: Option<i64>,
) -> Result<ops::keyframes::Pick> {
    let at = at
        .as_ref()
        .map(|a| {
            a.to_vec()
                .iter()
                .map(|t| resolve(p, t, playhead))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    Ok(ops::keyframes::Pick {
        frames: frames.as_ref().map(OneOrMany::to_vec),
        at,
    })
}

pub fn resolve_cue(p: &Project, r: &str, playhead: Option<i64>) -> Result<String> {
    if let Some((track, at)) = r.split_once('@') {
        let t = p
            .subtitle_track(track)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {track}")))?;
        let frame = resolve(p, &TimeSpec::parse(at)?, playhead)?;
        let ci = ops::subtitles::cue_at(t, frame)
            .ok_or_else(|| Error::not_found(format!("no cue on {track} at frame {frame}")))?;
        return Ok(t.cues[ci].id.clone());
    }
    p.cue(r)
        .map(|c| c.id.clone())
        .ok_or_else(|| Error::not_found(format!("no cue {r}")))
}

fn resolve_cues(p: &Project, refs: &[String], playhead: Option<i64>) -> Result<Vec<String>> {
    refs.iter().map(|r| resolve_cue(p, r, playhead)).collect()
}

pub fn source_context(
    p: &Project,
    frames: i64,
    marks: &Marks,
    playhead: Option<i64>,
) -> TimeContext {
    TimeContext {
        fps: p.fps(),
        start_tc: 0,
        drop_frame: p.counts_drop_frame(),
        end: frames,
        mark_in: marks.mark_in,
        mark_out: marks.mark_out,
        playhead,
    }
}

pub fn media_context(p: &Project, media: &Media, playhead: Option<i64>) -> TimeContext {
    let (fps, drop_frame) = p.clip_rate(media);
    TimeContext {
        fps,
        drop_frame,
        ..source_context(p, p.clip_frames(media), &media.marks, playhead)
    }
}

pub fn compound_context(p: &Project, k: &Compound, playhead: Option<i64>) -> TimeContext {
    TimeContext {
        fps: k.fps,
        drop_frame: k.counts_drop_frame(),
        ..source_context(
            p,
            ops::compound::length(p, k),
            p.compound_sheet(k).marks,
            playhead,
        )
    }
}

pub fn timeline_context(p: &Project, id: &str, playhead: Option<i64>) -> Option<TimeContext> {
    let (t, sheet) = p.sheets().find(|(t, _)| t.id == id)?;
    let own = t
        .own
        .unwrap_or_else(|| crate::model::TimelineSettings::of(&p.settings));
    let end = ops::compound::end_of(sheet.tracks);
    Some(TimeContext {
        fps: own.fps,
        start_tc: t.start_tc,
        drop_frame: own.counts_drop_frame(),
        end,
        mark_in: sheet.marks.mark_in,
        mark_out: sheet.marks.mark_out,
        playhead,
    })
}

fn resolve_sources(p: &Project, params: &SourceParams, env: &dyn Env) -> Result<Vec<Source>> {
    let sources = if params.tape {
        if !params.media.is_empty()
            || params.range.is_some()
            || params.compound.is_some()
            || params.timeline.is_some()
            || params.adjustment
        {
            return Err(Error::usage(
                "a tape-span edit takes the marked range; leave out media, compound, timeline, \
                 adjustment and range",
            ));
        }
        tape_sources(p, params)?
    } else {
        if params.media.is_empty()
            && params.generator.is_none()
            && params.compound.is_none()
            && params.timeline.is_none()
            && !params.adjustment
        {
            return Err(Error::usage(
                "media, generator, compound, timeline or adjustment is required (or tape: true \
                 for the Source Tape span)",
            ));
        }
        vec![source(p, params)?]
    };
    let kept: Vec<Source> = sources
        .into_iter()
        .flat_map(|s| {
            let left_out = p
                .media(&s.media)
                .map(|m| p.left_out_frames(m, s.phase))
                .unwrap_or_default();
            crate::model::uncovered(s.range.0, s.range.1, &left_out)
                .into_iter()
                .map(move |range| Source { range, ..s.clone() })
        })
        .collect();
    if kept.is_empty() {
        return Err(Error::invalid(
            "every frame of the range is left out (media.leave_out)",
        ));
    }
    let kept: Vec<Source> = kept.into_iter().map(|s| decomposing(s, env)).collect();
    routed(params, &kept)?;
    let fixed = !env.create_tracks_on_edit();
    kept.into_iter()
        .map(|s| source_rows(p, params, fixed, s))
        .collect()
}

fn source_parts(p: &Project, s: &Source) -> (bool, usize) {
    if s.generator.is_some() || s.adjustment {
        return (true, 0);
    }
    if let Some(k) = s.compound.as_deref().and_then(|id| p.compound(id)) {
        let audio = match k.multicam {
            true => crate::multicam::audio_layout(p, k).len(),
            false => usize::from(k.has_sound()),
        };
        return (k.has_picture() || audio == 0, audio);
    }
    p.media(&s.media).map_or((false, 0), |m| {
        (m.info.video.is_some(), m.info.sound_tracks().len())
    })
}

fn audio_number(track: &str) -> Option<usize> {
    track
        .strip_prefix('A')?
        .parse()
        .ok()
        .filter(|&n| (1..=ops::AUDIO_TRACKS as usize).contains(&n))
}

fn source_rows(p: &Project, params: &SourceParams, fixed: bool, s: Source) -> Result<Source> {
    let mut s = Source {
        fixed_tracks: fixed,
        backtime: params.backtime,
        ..s
    };
    if params.source_tracks.is_empty() {
        return Ok(s);
    }
    if s.decompose {
        return Err(Error::usage(
            "source_tracks does not go with Decompose Compound Clips On Edit: use inner_tracks",
        ));
    }
    let (picture, sounds) = source_parts(p, &s);
    for (from, to) in &params.source_tracks {
        if from == "V1" && picture {
            match to {
                None => s.audio_only = true,
                Some(t) if p.track(t).is_some_and(|x| x.kind == TrackKind::Video) => {
                    if s.track.as_ref().is_some_and(|given| given != t) {
                        return Err(Error::usage(format!(
                            "track and source_tracks V1 name two tracks: {} and {t}",
                            s.track.as_deref().unwrap_or_default()
                        )));
                    }
                    s.track = Some(t.clone());
                }
                Some(t) => return Err(Error::usage(format!("V1 cannot go on {t}"))),
            }
            continue;
        }
        let Some(row) = audio_number(from).map(|n| n - 1).filter(|&n| n < sounds) else {
            if params.tape {
                continue;
            }
            return Err(Error::not_found(format!("the source has no {from}")));
        };
        if let Some(t) = to
            && audio_number(t).is_none()
        {
            return Err(Error::usage(format!("{from} cannot go on {t}")));
        }
        s.sound_rows.insert(row, to.clone());
    }
    if s.video_only && s.audio_only {
        return Err(Error::invalid(
            "no track of the source goes on the timeline",
        ));
    }
    if picture && s.track.as_deref().and_then(audio_number).is_some() {
        s.audio_only = !s.video_only;
    }
    if s.video_only || (picture && !s.audio_only) {
        return Ok(s);
    }
    let base = match &s.track {
        Some(t) => audio_number(t).unwrap_or(1),
        None => 1,
    };
    let lead = (0..sounds).find_map(|k| {
        let row = match s.sound_rows.get(&k) {
            Some(None) => return None,
            Some(Some(row)) => row.clone(),
            None => format!("A{}", base + k),
        };
        let kept = !fixed || row == "A1" || p.track(&row).is_some();
        kept.then_some((k, row))
    });
    let Some((k, row)) = lead else {
        return Err(Error::invalid(
            "no track of the source goes on the timeline",
        ));
    };
    s.lead_sound = k;
    if k > 0 || s.sound_rows.contains_key(&k) {
        s.track = Some(row);
        for j in (0..sounds).filter(|&j| j != k) {
            s.sound_rows
                .entry(j)
                .or_insert_with(|| Some(format!("A{}", base + j)));
        }
    }
    Ok(s)
}

fn routed<'a>(params: &SourceParams, sources: impl IntoIterator<Item = &'a Source>) -> Result<()> {
    match !params.inner_tracks.is_empty() && sources.into_iter().any(|s| !s.decompose) {
        true => Err(Error::usage(
            "inner_tracks needs a compound clip and Decompose Compound Clips On Edit",
        )),
        false => Ok(()),
    }
}

fn decomposing(s: Source, env: &dyn Env) -> Source {
    Source {
        decompose: s.compound.is_some() && env.decompose_on_edit(),
        ..s
    }
}

fn tape_sources(p: &Project, params: &SourceParams) -> Result<Vec<Source>> {
    if params.adjustment
        || ops::generators::source_of(params.generator, &params.settings)?.is_some()
    {
        return Err(Error::usage(
            "a tape-span edit takes the marked range; leave out generator and adjustment",
        ));
    }
    let tm = &p.tape_marks;
    let (Some(mark_in), Some(mark_out)) = (tm.mark_in, tm.mark_out) else {
        return Err(Error::invalid("a Source Tape edit needs both In and Out"));
    };
    if tm.order.is_empty() {
        return Err(Error::invalid("Source Tape marks have no media order"));
    }
    let entries = crate::render::tape(p, &tm.order)?.1;
    let pieces = crate::render::span_pieces(&entries, mark_in, mark_out);
    if pieces.is_empty() {
        return Err(Error::invalid("Source Tape marks cover no media"));
    }
    Ok(pieces
        .into_iter()
        .map(|piece| Source {
            media: piece.media,
            range: piece.range,
            phase: 0.0,
            video_only: params.video_only,
            audio_only: params.audio_only,
            track: params.track.clone(),
            generator: None,
            compound: None,
            decompose: false,
            inner_tracks: BTreeMap::new(),
            adjustment: false,
            sound_rows: BTreeMap::new(),
            lead_sound: 0,
            fixed_tracks: false,
            backtime: false,
            parts: None,
        })
        .collect())
}

fn clip_ids(ids: &[String]) -> Value {
    let mut v = json!({ "clip": ids.first().cloned().unwrap_or_default() });
    if ids.len() > 1 {
        v["clips"] = json!(ids);
    }
    v
}

fn matte_target(p: &Project, matte: Option<&crate::model::Matte>, bin: bool) -> Result<()> {
    let Some(of) = matte.and_then(|m| m.of.as_deref()) else {
        return Ok(());
    };
    if bin {
        return Err(Error::usage(
            "a clip matte goes with its pool item: give no bin",
        ));
    }
    let item = p
        .pooled(of)
        .ok_or_else(|| Error::not_found(format!("no media {of}")))?;
    if item.matte.is_some() {
        return Err(Error::invalid(format!("{of} is a matte itself")));
    }
    Ok(())
}

fn remove_media(p: &mut Project, media: &str) {
    let mattes: Vec<String> = p.clip_mattes(media).map(|m| m.id.clone()).collect();
    for m in &mattes {
        remove_media(p, m);
    }
    if let Some(m) = p.media.iter_mut().find(|m| m.id == media) {
        m.removed = true;
        m.bin.clear();
    }
    for g in &mut p.groups {
        g.dropped.retain(|m| m != media);
        for row in &mut g.rows {
            row.clips.retain(|c| c.media != media);
        }
        g.rows.retain(|row| !row.clips.is_empty());
    }
    p.groups.retain(|g| !g.rows.is_empty());
    forget_tape_marks(p, media);
}

fn touches_timelines(request: &Request) -> bool {
    matches!(
        request,
        Request::TimelineNew(_)
            | Request::TimelineOpen { .. }
            | Request::TimelineRename { .. }
            | Request::TimelineDuplicate { .. }
            | Request::TimelineDelete { .. }
            | Request::TimelineSet(_)
            | Request::TimelineImport { .. }
            | Request::CompoundOpen { .. }
            | Request::CompoundClose { .. }
            | Request::CompoundSet { .. }
            | Request::BinsRemove { .. }
            | Request::BinsRename { .. }
            | Request::MediaMove { .. }
            | Request::ProjectSet(_)
    )
}

fn subtitle_mutation(request: &Request) -> bool {
    match request {
        Request::TrackAdd {
            kind: NewTrack::Subtitle,
            ..
        }
        | Request::EditPaste { cues: Some(_), .. }
        | Request::SubtitlesAdd { .. }
        | Request::SubtitlesSet { .. }
        | Request::SubtitlesSetWord { .. }
        | Request::SubtitlesMatchSpeaker { .. }
        | Request::SubtitlesMove { .. }
        | Request::SubtitlesRemove { .. }
        | Request::SubtitlesSplit { .. }
        | Request::SubtitlesJoin { .. }
        | Request::SubtitlesImport { .. }
        | Request::SubtitlesTranscribe { .. }
        | Request::SubtitlesTimeWords { .. }
        | Request::SubtitlesRetime { .. } => true,
        Request::TrackRemove { track, .. } => track.starts_with('S'),
        Request::TrackMove { track, to } => track.starts_with('S') || to.starts_with('S'),
        _ => false,
    }
}

fn drop_unused_removed(p: &mut Project) {
    while let Some(pos) = p
        .compounds
        .iter()
        .position(|k| k.removed && !p.is_compound_used(&k.id))
    {
        p.compounds.remove(pos);
    }
    if !p.media.iter().any(|m| m.removed) {
        return;
    }
    loop {
        let unused: HashSet<String> = (p.media.iter())
            .filter(|m| m.removed && !p.is_used(&m.id) && p.clip_mattes_kept(&m.id).is_none())
            .map(|m| m.id.clone())
            .collect();
        if unused.is_empty() {
            return;
        }
        p.media.retain(|m| !unused.contains(&m.id));
    }
}

fn copied_json(
    p: &Project,
    clips: Vec<crate::model::TrackClip>,
    compounds: Vec<Compound>,
) -> Value {
    let mut out = json!({ "clips": clips, "fps": p.fps() });
    if !compounds.is_empty() {
        out["compounds"] = json!(compounds);
    }
    out
}

fn forget_tape_marks(p: &mut Project, media: &str) {
    if p.tape_marks.order.iter().any(|m| m == media) {
        p.tape_marks = Default::default();
    }
}

fn tape_marks_json(p: &Project, entries: &[crate::render::TapeEntry]) -> Value {
    let m = &p.tape_marks;
    let pieces = match crate::render::active_span(entries, m.mark_in, m.mark_out) {
        Some((a, b)) => crate::render::span_pieces(entries, a, b),
        None => Vec::new(),
    };
    json!({
        "in": m.mark_in,
        "out": m.mark_out,
        "order": m.order,
        "pieces": pieces.iter().map(|s| json!({
            "media": s.media, "in": s.range.0, "out": s.range.1,
        })).collect::<Vec<_>>(),
    })
}

fn block_range(p: &Project, params: &SourceParams, what: &str) -> Result<(i64, i64)> {
    let frames = ops::titles::default_length(p);
    let range = match &params.range {
        None => (0, frames),
        Some(r) => source_context(p, frames, &Marks::default(), None).range(r)?,
    };
    if range.0 < 0 || range.0 >= range.1 {
        return Err(Error::invalid(format!(
            "source range {}..{} of {what} is empty",
            range.0, range.1
        )));
    }
    Ok(range)
}

fn generator_source(p: &Project, params: &SourceParams, generator: Generator) -> Result<Source> {
    if !params.media.is_empty() || params.adjustment {
        return Err(Error::usage(
            "give one of media, generator, compound or adjustment",
        ));
    }
    let range = block_range(p, params, "a generator")?;
    Ok(Source {
        media: String::new(),
        range,
        phase: 0.0,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track: params.track.clone(),
        generator: Some(generator),
        compound: None,
        decompose: false,
        inner_tracks: BTreeMap::new(),
        adjustment: false,
        sound_rows: BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts: None,
    })
}

fn adjustment_source(p: &Project, params: &SourceParams) -> Result<Source> {
    if !params.media.is_empty()
        || params.compound.is_some()
        || ops::generators::source_of(params.generator, &params.settings)?.is_some()
    {
        return Err(Error::usage(
            "give one of media, generator, compound or adjustment",
        ));
    }
    let range = block_range(p, params, "an adjustment clip")?;
    Ok(Source {
        media: String::new(),
        range,
        phase: 0.0,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track: params.track.clone(),
        generator: None,
        compound: None,
        decompose: false,
        inner_tracks: BTreeMap::new(),
        adjustment: true,
        sound_rows: BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts: None,
    })
}

fn marked(p: &Project, media: &Media, params: &SourceParams) -> Result<(i64, i64)> {
    Ok(marked_parts(p, media, params)?.0)
}

fn marked_parts(
    p: &Project,
    media: &Media,
    params: &SourceParams,
) -> Result<((i64, i64), Option<ops::parts::Split>)> {
    match &params.range {
        Some(r) => Ok((media_context(p, media, None).range(r)?, None)),
        None => Ok(ops::parts::marked(
            p,
            media,
            params.video_only,
            params.audio_only,
        )),
    }
}

enum MarkTarget {
    Media,
    Compound(String),
    Timeline(String),
}

fn mark_target(
    p: &Project,
    media: &str,
    compound: Option<&str>,
    timeline: Option<&str>,
) -> Result<MarkTarget> {
    let count = usize::from(!media.is_empty())
        + usize::from(compound.is_some())
        + usize::from(timeline.is_some());
    if count > 1 {
        return Err(Error::usage(
            "give media, compound or timeline, not more than one",
        ));
    }
    if let Some(q) = compound {
        return ops::compound::pooled_id(p, q).map(MarkTarget::Compound);
    }
    if let Some(q) = timeline {
        return ops::timelines::find(p, q).map(MarkTarget::Timeline);
    }
    Ok(MarkTarget::Media)
}

fn compound_source(p: &Project, params: &SourceParams, query: &str) -> Result<Source> {
    let id = ops::compound::pooled_id(p, query)?;
    ops::compound::placeable(p, &id)?;
    let k = p.pooled_compound(&id).expect("placeable finds it");
    block_source(p, params, k, ops::compound::marked(p, k))
}

fn nested_source(p: &Project, params: &SourceParams, query: &str) -> Result<Source> {
    let id = ops::nested::id_of(p, query)?;
    ops::nested::placeable(p, &id)?;
    let k = p.compound(&id).expect("placeable finds it");
    block_source(p, params, k, ops::nested::span(p, k))
}

fn block_source(
    p: &Project,
    params: &SourceParams,
    k: &Compound,
    marked: (i64, i64),
) -> Result<Source> {
    let given = [
        !params.media.is_empty(),
        params.generator.is_some(),
        params.compound.is_some(),
        params.timeline.is_some(),
        params.adjustment,
    ];
    if given.into_iter().filter(|&g| g).count() > 1 {
        return Err(Error::usage(
            "give one of media, generator, compound, timeline or adjustment",
        ));
    }
    let id = k.id.clone();
    let (a, b) = match &params.range {
        None => match marked {
            (a, b) if a >= b => {
                return Err(Error::invalid(format!(
                    "the In of {} is past its end",
                    k.name
                )));
            }
            ab => ab,
        },
        Some(r) => compound_context(p, k, None).range(r)?,
    };
    let range = ops::compound::host_span(p, k, (a, b));
    if b > a && range.1 <= range.0 {
        return Err(Error::invalid(
            "the marked range is shorter than one timeline frame",
        ));
    }
    Ok(Source {
        media: String::new(),
        range,
        phase: 0.0,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track: params.track.clone(),
        generator: None,
        compound: Some(id),
        decompose: false,
        inner_tracks: inner_tracks(p, k, &params.inner_tracks)?,
        adjustment: false,
        sound_rows: BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts: None,
    })
}

fn inner_tracks(
    p: &Project,
    k: &Compound,
    asked: &BTreeMap<String, Option<String>>,
) -> Result<BTreeMap<String, Option<String>>> {
    for (inner, to) in asked {
        let Some(t) = p.compound_tracks(k).iter().find(|t| &t.id == inner) else {
            return Err(Error::not_found(format!("{} has no track {inner}", k.name)));
        };
        let Some(to) = to else {
            continue;
        };
        match p.track(to) {
            None => return Err(Error::not_found(format!("no track {to}"))),
            Some(x) if x.kind != t.kind => {
                return Err(Error::usage(format!("{inner} cannot go on {to}")));
            }
            Some(_) => {}
        }
    }
    Ok(asked.clone())
}

fn source(p: &Project, params: &SourceParams) -> Result<Source> {
    if let Some(query) = &params.timeline {
        return nested_source(p, params, query);
    }
    if let Some(query) = &params.compound {
        return compound_source(p, params, query);
    }
    if params.adjustment {
        return adjustment_source(p, params);
    }
    if let Some(generator) = ops::generators::source_of(params.generator, &params.settings)? {
        return generator_source(p, params, generator);
    }
    let media = p
        .pooled(&params.media)
        .ok_or_else(|| Error::not_found(format!("no media {}", params.media)))?;
    let (marked, split) = marked_parts(p, media, params)?;
    let ((first, end), phase) = p.on_timeline(media, marked);
    if marked.1 > marked.0 && end <= first {
        return Err(Error::invalid(
            "the marked range is shorter than one timeline frame",
        ));
    }
    let limit = p.media_limit(media);
    let range = (first, end.min(limit));
    let on = |r: (i64, i64)| {
        let ((x, y), _) = p.on_timeline(media, r);
        (x, y.min(limit))
    };
    let parts = split.map(|(v, a)| ops::parts::Parts {
        video: on(v),
        audio: on(a),
    });
    Ok(Source {
        media: params.media.clone(),
        range,
        phase,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track: params.track.clone(),
        generator: None,
        compound: None,
        decompose: false,
        inner_tracks: BTreeMap::new(),
        adjustment: false,
        sound_rows: BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts,
    })
}

fn moved(playhead: Option<i64>, to: impl FnOnce(i64) -> i64) -> Value {
    match playhead.map(|t| (t, to(t))) {
        Some((t, to)) if to != t => json!({ "playhead": to }),
        _ => Value::Null,
    }
}

fn deleted_playhead(playhead: Option<i64>, taken: &[(i64, i64)], held: bool) -> Value {
    match held {
        true => moved(playhead, |t| {
            (taken.iter())
                .find(|&&(a, b)| a <= t && t < b)
                .map_or(t, |&(a, _)| a)
        }),
        false => past_cuts(playhead, taken),
    }
}

fn past_cuts(playhead: Option<i64>, taken: &[(i64, i64)]) -> Value {
    moved(playhead, |t| ops::past_cuts(t, taken))
}

fn marked_any(marks: &Marks) -> bool {
    let span = marks.span();
    span.mark_in.is_some() || span.mark_out.is_some()
}

fn by_parts(
    p: &mut Project,
    sources: &[Source],
    marked: bool,
    edit: impl FnOnce(&mut Project) -> Result<Vec<String>>,
) -> Result<Vec<String>> {
    let held = p.marks.clone();
    p.marks = match marked {
        true => ops::parts::spanned(&held),
        false => Marks::default(),
    };
    let ids = edit(p);
    p.marks = held.clone();
    let timeline = match marked {
        true => held,
        false => Marks::default(),
    };
    Ok(ops::parts::trim(p, ids?, sources, &timeline))
}

fn need(at: Option<i64>, what: &str) -> Result<i64> {
    at.ok_or_else(|| Error::usage(format!("{what} is required (no live playhead)")))
}

fn need_timeline(p: &mut Project) -> Result<()> {
    if p.timelines.is_empty() && p.compound_path.is_empty() && !p.is_fresh_sheet() {
        if !p.has_sheet() {
            return Err(Error::invalid(
                "the project has no timeline: make one with timeline.new",
            ));
        }
        p.keep_sheet();
    }
    Ok(())
}

fn uses_powergrades(request: &Request) -> bool {
    match request {
        Request::GalleryGrab { .. }
        | Request::GalleryLabel { .. }
        | Request::GalleryMemoryCopy { .. }
        | Request::GalleryMemoryToStill { .. }
        | Request::GalleryRemove { .. }
        | Request::GalleryMove { .. }
        | Request::GalleryAlbumAdd { .. }
        | Request::GalleryAlbumRename { .. }
        | Request::GalleryAlbumRemove { .. }
        | Request::GalleryApply { .. }
        | Request::GalleryAppend { .. } => true,
        Request::Apply { commands, .. } => commands.iter().any(uses_powergrades),
        _ => false,
    }
}

fn batch(
    p: &mut Project,
    pg: &mut crate::model::PowerGrades,
    commands: &[Request],
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
    mut labels: Option<&mut Vec<String>>,
) -> Result<Value> {
    let mut results = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        if matches!(
            cmd,
            Request::HistoryUndo { .. }
                | Request::HistoryRedo { .. }
                | Request::HistoryGo { .. }
                | Request::HistoryMark { .. }
                | Request::HistoryUnmark { .. }
                | Request::HistoryRestore { .. }
                | Request::HistoryRevert { .. }
                | Request::Apply { .. }
        ) || cmd.in_queue()
        {
            return Err(Error::usage(format!(
                "entry {}: {} cannot be batched",
                i + 1,
                cmd.method()
            )));
        }
        let r = if cmd.is_mutation() {
            if let Some(labels) = labels.as_deref_mut() {
                labels.push(label_of(cmd, p, playhead));
            }
            ops::grade_versions::stores_filled(p);
            let r = mutate(p, pg, cmd, env, playhead, dry_run)
                .and_then(|v| need_timeline(p).map(|()| v));
            ops::nested::ends_kept(p);
            ops::nested::synced(p);
            r
        } else {
            query(p, &Labels::default(), cmd, env, playhead, dry_run)
        };
        results.push(r.map_err(|e| {
            Error::new(
                e.code,
                format!("entry {} ({}): {}", i + 1, cmd.method(), e.message),
            )
        })?);
    }
    Ok(json!({ "results": results }))
}

pub fn trimmed(p: &Project, request: &Request, env: &dyn Env) -> Result<Project> {
    let mut pg = match uses_powergrades(request) {
        true => env.load_powergrades()?,
        false => crate::model::PowerGrades::default(),
    };
    let one = |q: &mut Project, pg: &mut crate::model::PowerGrades, r: &Request| match r {
        Request::EditTrim { .. }
        | Request::EditRoll { .. }
        | Request::EditAudioRoll { .. }
        | Request::EditSlip { .. }
        | Request::EditSlide { .. } => mutate(q, pg, r, env, None, true).map(drop),
        _ => Err(Error::usage(format!("{} is not a trim", r.method()))),
    };
    let mut q = p.clone();
    match request {
        Request::Apply { commands, .. } => {
            commands.iter().try_for_each(|r| one(&mut q, &mut pg, r))?
        }
        r => one(&mut q, &mut pg, r)?,
    }
    Ok(q)
}

fn mutate(
    p: &mut Project,
    pg: &mut crate::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    let before = match request {
        Request::EditPaste { .. } => None,
        _ => ops::automation::Before::of(p),
    };
    let swapped = match touches_timelines(request) {
        true => None,
        false => ops::layers::swap_in(p, request)?,
    };
    let out = edited(p, pg, request, env, playhead, dry_run);
    if let Some(s) = swapped {
        ops::layers::swap_out(p, s);
    }
    let out = out?;
    if let Some(before) = before {
        ops::automation::follow(&before, p);
    }
    Ok(out)
}

fn edited(
    p: &mut Project,
    pg: &mut crate::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    if !p.compound_path.is_empty() && subtitle_mutation(request) {
        return Err(Error::invalid("compound clips do not hold subtitles"));
    }
    Ok(match request {
        Request::ProjectSet(set) => {
            project_set(p, set, env)?;
            if set.download && !dry_run {
                let ids: Vec<String> = p
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                    .collect();
                ready_retimes(env, p, &ids)?;
                let media = crate::otio::used_media(p, None);
                let set = ops::UpscaleSet::default();
                for upscaler in ops::ai_upscalers(p, &media, &set) {
                    env.ai_upscaler(upscaler, true)?;
                }
            }
            Value::Null
        }
        Request::MediaAdd {
            paths,
            bin,
            sequence,
            fps,
            matte,
        } => {
            if fps.is_some() && !sequence {
                return Err(Error::usage(
                    "fps is the frame rate of image sequences: add them with sequence",
                ));
            }
            matte_target(p, matte.as_ref(), bin.is_some())?;
            let mut ids = Vec::new();
            let mut files = PoolFiles::of(p);
            for path in paths {
                let probed = match sequence {
                    true => env.probe_sequence(path, fps.unwrap_or(p.fps()))?,
                    false => env.probe(path)?,
                };
                if matte.is_some() && probed.info.video.is_none() {
                    return Err(Error::invalid(format!(
                        "{} has no pictures to be a matte",
                        path.display()
                    )));
                }
                let still = still_secs(p, env)?;
                let (id, subclips) = add_media(p, &mut files, (probed, matte.as_ref()), still);
                for id in std::iter::once(id).chain(subclips) {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
            if let Some(bin) = bin {
                ops::move_media(p, &ids, bin)?;
            }
            json!({ "media": ids })
        }
        Request::MediaAddFolder {
            path,
            bin,
            sequence,
            fps,
        } => {
            if fps.is_some() && !sequence {
                return Err(Error::usage(
                    "fps is the frame rate of image sequences: add them with sequence",
                ));
            }
            let parent = bin.clone().unwrap_or_default();
            if !ops::has_bin(p, &parent) {
                return Err(Error::not_found(format!(
                    "no bin {parent:?}; add it with bins.add"
                )));
            }
            let folder = env.read_folder(path)?;
            let name = folder.name().trim().to_string();
            if name.is_empty() {
                return Err(Error::usage(format!(
                    "{} has no name to give its bin",
                    path.display()
                )));
            }
            let top = match parent.is_empty() {
                true => name,
                false => format!("{parent}/{name}"),
            };
            let mut out = FolderImport {
                sequence: *sequence,
                fps: *fps,
                ..FolderImport::default()
            };
            let mut files = PoolFiles::of(p);
            add_folder(p, env, &mut files, &folder, &top, &mut out)?;
            if out.media.is_empty() {
                return Err(Error::media(no_media(path, &out.skipped)));
            }
            json!({ "bin": top, "media": out.media, "skipped": out.skipped })
        }
        Request::MediaMove { media, bin } => {
            ops::move_media(p, &media.to_vec(), bin)?;
            Value::Null
        }
        Request::TimelineNew(new) => json!({ "id": ops::timelines::new(p, new)? }),
        Request::TimelineOpen { timeline } => {
            json!({ "id": ops::timelines::open(p, timeline)? })
        }
        Request::TimelineRename { timeline, name } => {
            ops::timelines::rename(p, timeline, name)?;
            Value::Null
        }
        Request::TimelineDuplicate { timeline } => {
            json!({ "id": ops::timelines::duplicate(p, timeline.as_deref())? })
        }
        Request::TimelineDelete { timeline } => {
            let gone = ops::timelines::delete(p, &timeline.to_vec())?;
            json!({ "deleted": gone, "open": p.open_id() })
        }
        Request::TimelineSet(set) => {
            ops::timelines::set(p, set, playhead)?;
            Value::Null
        }
        Request::CompoundOpen { clip, compound } => match (clip, compound) {
            (Some(clip), None) => {
                let id = resolve_clip(p, clip, playhead)?;
                if let Some(cid) = p.clip(&id).and_then(|c| c.compound.clone())
                    && p.compound(&cid)
                        .is_some_and(|k| k.tracks.is_empty() && k.kept_otio.is_some())
                {
                    let played = p
                        .compound(&cid)
                        .map(|k| otio::played_by(p, k))
                        .unwrap_or_default();
                    let at = Lookup {
                        played: &played,
                        ..Lookup::default()
                    };
                    let mut seen = seeded_compounds(p);
                    let _ = unpack_compound(p, &cid, env, at, 8, &mut seen, &mut Vec::new());
                }
                ops::compound::open_clip(p, &id)?
            }
            (None, Some(compound)) => ops::compound::open_pooled(p, compound)?,
            (None, None) => return Err(Error::usage("give `clip` or `compound`")),
            (Some(_), Some(_)) => return Err(Error::usage("give `clip` or `compound`, not both")),
        },
        Request::CompoundClose { to } => ops::compound::close(p, *to)?,
        Request::CompoundSet {
            clip,
            compound,
            name,
            start_tc,
        } => {
            if clip.is_some() && compound.is_some() {
                return Err(Error::usage("give `clip` or `compound`, not both"));
            }
            let id = match clip {
                Some(clip) => Some(resolve_clip(p, clip, playhead)?),
                None => None,
            };
            let target = match (&id, compound) {
                (Some(id), _) => ops::compound::SetTarget::Clip(id),
                (None, Some(compound)) => ops::compound::SetTarget::Pooled(compound),
                (None, None) => ops::compound::SetTarget::Open,
            };
            ops::compound::set(p, target, name.as_deref(), start_tc.as_ref())?
        }
        Request::BinsAdd { path } => {
            ops::add_bin(p, path)?;
            Value::Null
        }
        Request::BinsRemove { path } => {
            if path.is_empty() || !ops::has_bin(p, path) {
                return Err(Error::not_found(format!("no bin {path:?}")));
            }
            let inside = p.pool_media().filter(|m| ops::within(&m.bin, path));
            let media: Vec<String> = inside.map(|m| m.id.clone()).collect();
            for m in &media {
                remove_media(p, m);
            }
            ops::remove_bin(p, path)?;
            Value::Null
        }
        Request::BinsRename { path, to } => {
            ops::rename_bin(p, path, to)?;
            Value::Null
        }
        Request::MulticamCreate {
            media,
            sync,
            name,
            bin,
            rows,
        } => {
            let new = crate::multicam::NewGroup {
                sync: *sync,
                rows: rows.as_deref(),
                name: name
                    .clone()
                    .unwrap_or_else(|| format!("Media Sync {}", env.local_stamp())),
                bin: bin.as_deref().unwrap_or_default(),
            };
            let made = crate::multicam::create(p, env, &media.to_vec(), new)?;
            let g = p.group(&made.id).expect("just made");
            let mut v = crate::multicam::group_json(p, g);
            if !made.unmatched.is_empty() {
                v["unmatched"] = json!(made.unmatched);
            }
            v
        }
        Request::MulticamClip {
            media,
            sync,
            full_extents,
            name,
            bin,
            audio,
        } => {
            let new = crate::multicam::NewClip {
                sync: *sync,
                full_extents: *full_extents,
                name: name.as_deref(),
                bin: bin.as_deref().unwrap_or_default(),
                audio: *audio,
            };
            let made = crate::multicam::new_clip(p, env, &media.to_vec(), new)?;
            let mut v = json!({ "compound": made.id });
            if !made.unmatched.is_empty() {
                v["unmatched"] = json!(made.unmatched);
            }
            v
        }
        Request::MulticamCut { angle, at, tracks } => {
            let at = speed_at(p, at.as_ref(), playhead, "multicam.cut")?;
            json!({ "clips": crate::multicam::cut(p, *angle, at, *tracks)? })
        }
        Request::MulticamSwitch {
            angle,
            clips,
            at,
            tracks,
        } => {
            let ids = match clips.is_empty() {
                false => ops::linked::with_ties(p, &resolve_clips(p, clips, playhead)?),
                true => {
                    let at = speed_at(p, at.as_ref(), playhead, "multicam.switch")?;
                    crate::multicam::parts_at(p, at, *tracks)
                }
            };
            json!({ "clips": crate::multicam::switch(p, *angle, ids, *tracks)? })
        }
        Request::MulticamSmartSwitch {
            clips,
            at,
            min_duration,
            delay,
            auto_wide,
            wide_angle,
            wide_frequency,
            wide_intro_outro,
            wide_silence,
            switch,
            quality,
            audio_only,
            download,
        } => {
            let ids = if clips.is_empty() {
                Vec::new()
            } else {
                resolve_clips(p, clips, playhead)?
            };
            let at = if ids.is_empty() {
                Some(speed_at(p, at.as_ref(), playhead, "multicam.smart_switch")?)
            } else {
                None
            };
            let settings = ops::smart_switch::SmartSwitchSettings {
                min_duration: *min_duration,
                delay: *delay,
                auto_wide: *auto_wide,
                wide_angle: wide_angle.clone(),
                wide_frequency: *wide_frequency,
                wide_intro_outro: *wide_intro_outro,
                wide_silence: *wide_silence,
                switch: *switch,
                quality: *quality,
                audio_only: *audio_only,
                download: *download,
            };
            json!(ops::smart_switch::apply(p, env, &ids, at, &settings)?)
        }
        Request::MulticamSet { group, rows } => {
            crate::multicam::set_rows(p, group, rows)?;
            let g = p.group(group).expect("just set");
            crate::multicam::group_json(p, g)
        }
        Request::MulticamPlace { group, media, at } => {
            crate::multicam::place(p, group, media, *at)?;
            let g = p.group(group).expect("just placed");
            crate::multicam::group_json(p, g)
        }
        Request::MulticamRemove { group } => {
            crate::multicam::remove(p, group)?;
            Value::Null
        }
        Request::MulticamRename { group, name } => {
            crate::multicam::group_mut(p, group)?.name = name.clone();
            Value::Null
        }
        Request::MulticamMove { group, bin } => {
            crate::multicam::move_to_bin(p, group, bin)?;
            Value::Null
        }
        Request::MulticamPick { media, at } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            json!(crate::multicam::pick(p, media, need(at, "at")?)?)
        }
        Request::MediaRemove { media } => {
            p.pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            remove_media(p, media);
            Value::Null
        }
        Request::MediaRelink {
            media,
            path,
            search,
        } => relink(p, env, media.as_ref(), path.as_deref(), search, dry_run)?,
        Request::ProxyGenerate { media, width, auto } => {
            proxy_generate(p, env, media.as_ref(), *width, *auto, dry_run)?
        }
        Request::ProxyRemove { media } => proxy_remove(p, env, media.as_ref(), dry_run)?,
        Request::MediaMarksSet {
            media,
            compound,
            timeline,
            part,
            mark_in,
            out,
            duration,
        } => {
            let target = mark_target(p, media, compound.as_deref(), timeline.as_deref())?;
            let (c, held) = match &target {
                MarkTarget::Compound(id) => {
                    let k = p.pooled_compound(id).expect("found above");
                    (
                        compound_context(p, k, None),
                        p.compound_sheet(k).marks.clone(),
                    )
                }
                MarkTarget::Timeline(id) => {
                    let c = timeline_context(p, id, None).expect("found above");
                    let held = p
                        .sheets()
                        .find(|(t, _)| t.id == *id)
                        .expect("found above")
                        .1
                        .marks
                        .clone();
                    (c, held)
                }
                MarkTarget::Media => {
                    let m = p
                        .pooled(media)
                        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
                    (media_context(p, m, None), m.marks.clone())
                }
            };
            let mut i = mark_in.as_ref().map(|t| c.resolve(t)).transpose()?;
            let mut o = out.as_ref().map(|t| c.resolve(t)).transpose()?;
            if let Some(d) = duration {
                (i, o) = mark_duration(d, &c, i.or(held.mark_in), o, &held)?;
            }
            if i.is_none() && o.is_none() {
                return Err(Error::usage(
                    "media.marks.set needs `in`, `out` or `duration`",
                ));
            }
            let marks = match &target {
                MarkTarget::Compound(id) => {
                    ops::compound::set_marks(p, id, *part, i.map(Some), o.map(Some))?
                }
                MarkTarget::Timeline(id) => {
                    ops::timelines::set_marks(p, id, *part, i.map(Some), o.map(Some))?
                }
                MarkTarget::Media => {
                    ops::set_media_marks(p, media, *part, i.map(Some), o.map(Some))?;
                    p.media(media).expect("exists").marks.clone()
                }
            };
            marks_json(&marks)
        }
        Request::MediaMarksClear {
            media,
            compound,
            timeline,
            part,
        } => {
            match mark_target(p, media, compound.as_deref(), timeline.as_deref())? {
                MarkTarget::Compound(id) => {
                    ops::compound::set_marks(p, &id, *part, Some(None), Some(None))?;
                }
                MarkTarget::Timeline(id) => {
                    ops::timelines::set_marks(p, &id, *part, Some(None), Some(None))?;
                }
                MarkTarget::Media => ops::set_media_marks(p, media, *part, Some(None), Some(None))?,
            }
            Value::Null
        }
        Request::MediaFlagsAdd {
            media,
            clips,
            color,
        } => {
            let ids = flag_targets(p, media.as_ref(), clips.as_ref(), playhead)?;
            ops::add_flag(p, &ids, color)?;
            json!({ "media": ids })
        }
        Request::MediaFlagsClear {
            media,
            clips,
            color,
        } => {
            let ids = flag_targets(p, media.as_ref(), clips.as_ref(), playhead)?;
            ops::clear_flags(p, &ids, color.as_deref())?;
            json!({ "media": ids })
        }
        Request::TapeMarksSet {
            mark_in,
            out,
            order,
        } => {
            if mark_in.is_none() && out.is_none() {
                return Err(Error::usage("tape.marks.set needs `in` and/or `out`"));
            }
            if order.is_empty() {
                return Err(Error::usage(
                    "tape.marks.set needs the tape's media, in order",
                ));
            }
            let entries = crate::render::tape(p, order)?.1;
            let end = entries.last().map(|e| e.start + e.frames).unwrap_or(0);
            let (cur_in, cur_out) = if p.tape_marks.order == *order {
                (p.tape_marks.mark_in, p.tape_marks.mark_out)
            } else {
                (None, None)
            };
            let ctx = TimeContext {
                fps: p.fps(),
                start_tc: 0,
                drop_frame: p.counts_drop_frame(),
                end,
                mark_in: cur_in,
                mark_out: cur_out,
                playhead: None,
            };
            let i = mark_in.as_ref().map(|t| ctx.resolve(t)).transpose()?;
            let o = out.as_ref().map(|t| ctx.resolve(t)).transpose()?;
            ops::set_tape_marks(p, i, o, order, &entries)?;
            tape_marks_json(p, &entries)
        }
        Request::TapeMarksClear { media } => {
            ops::clear_tape_marks(p, media.as_deref())?;
            Value::Null
        }
        Request::MediaRename { media, name } => {
            let m = p
                .media
                .iter_mut()
                .find(|m| &m.id == media && !m.removed)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            m.name = name.clone();
            Value::Null
        }
        Request::MediaSubclip {
            media,
            range,
            name,
            bin,
            full_extents,
        } => {
            if range.is_some() && *full_extents {
                return Err(Error::usage("give range or full_extents, not both"));
            }
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            let c = media_context(p, m, None);
            let span = match (range, *full_extents) {
                (Some(r), _) => c.range(r)?,
                (None, true) => (0, c.end),
                (None, false) => (
                    m.marks.mark_in.unwrap_or(0),
                    m.marks.mark_out.unwrap_or(c.end),
                ),
            };
            let id = ops::create_subclip(p, media, span, name, bin.as_deref())?;
            if *full_extents {
                ops::use_full_extents(p, &id)?;
            }
            json!({ "media": id })
        }
        Request::MediaSubclipSet {
            media,
            range,
            full_extents,
        } => {
            match (range, *full_extents) {
                (Some(_), true) => {
                    return Err(Error::usage("give range or full_extents, not both"));
                }
                (None, false) => return Err(Error::usage("give range or full_extents")),
                (None, true) => ops::use_full_extents(p, media)?,
                (Some(r), false) => {
                    let m = p
                        .pooled(media)
                        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
                    let whole = TimeContext {
                        end: p.whole_clip_frames(m),
                        mark_in: None,
                        mark_out: None,
                        ..media_context(p, m, None)
                    };
                    let span = whole.range(r)?;
                    ops::set_subclip_limits(p, media, span)?;
                }
            }
            forget_tape_marks(p, media);
            Value::Null
        }
        Request::MediaSet {
            media,
            color,
            camera,
            created,
            scene,
            shot,
            take,
            comment,
            color_space,
            input_lut,
            alpha_mode,
            upscale,
            sharpness,
            upscaler,
            download,
        } => {
            let set = ops::UpscaleSet {
                on: *upscale,
                sharpness: *sharpness,
                upscaler: *upscaler,
            };
            for id in media.to_vec() {
                pool_item(p, &id)?;
            }
            let notes = [camera, created, scene, shot, take, comment];
            if color.is_none()
                && notes.iter().all(|note| note.is_none())
                && color_space.is_none()
                && input_lut.is_none()
                && alpha_mode.is_none()
                && set.is_empty()
            {
                return Err(Error::usage(
                    "give color, camera, created, scene, shot, take, comment, color_space, \
                     input_lut, alpha_mode, or an Upscale field: upscale, sharpness or \
                     upscaler",
                ));
            }
            if let Some(path) = input_lut {
                let lut = checked_lut(env, path)?;
                ops::set_media_input_lut(p, &media.to_vec(), lut)?;
            }
            if let Some(color) = color {
                let color = (!color.is_empty()).then(|| color.clone());
                ops::set_media_color(p, &media.to_vec(), color)?;
            }
            if let Some(date) = created.as_deref().filter(|date| !date.is_empty())
                && !ops::is_date(date)
            {
                return Err(Error::invalid(format!(
                    "{date} is not a date; give YYYY-MM-DD"
                )));
            }
            let fields: [fn(&mut Media) -> &mut Option<String>; 6] = [
                |m| &mut m.camera,
                |m| &mut m.created,
                |m| &mut m.scene,
                |m| &mut m.shot,
                |m| &mut m.take,
                |m| &mut m.comment,
            ];
            for (note, field) in notes.into_iter().zip(fields) {
                if let Some(note) = note {
                    let note = (!note.is_empty()).then(|| note.clone());
                    for id in media.to_vec() {
                        field(pool_item_mut(p, &id)?).clone_from(&note);
                    }
                }
            }
            if let Some(space) = color_space {
                ops::set_media_color_space(p, &media.to_vec(), *space)?;
            }
            if let Some(mode) = alpha_mode {
                ops::set_media_alpha_mode(p, &media.to_vec(), *mode)?;
            }
            if *download && !dry_run {
                for upscaler in ops::ai_upscalers(p, &media.to_vec(), &set) {
                    env.ai_upscaler(upscaler, true)?;
                }
            }
            if !set.is_empty() {
                ops::set_media_upscale(p, &media.to_vec(), set)?;
            }
            Value::Null
        }
        Request::MediaLeaveOut { media, words, back } => {
            if words.is_empty() {
                return Err(Error::usage("name the words to leave out"));
            }
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            let c = media_context(p, m, None);
            let mut spans = Vec::with_capacity(words.len());
            for w in words {
                spans.push((c.resolve(&w.start)?, c.resolve(&w.end)?));
            }
            let left_out = ops::leave_out(p, media, &spans, *back)?;
            json!({ "left_out": left_out })
        }
        Request::MediaTranscriptsMain {
            media,
            stream,
            transcript,
        } => {
            let kept = env.transcripts(pool_item(p, media)?, *stream)?;
            if let Some(key) = transcript {
                known_transcript(&kept, media, key)?;
            }
            let m = pool_item_mut(p, media)?;
            transcripts::choice_mut(m, *stream).main = transcript.clone();
            transcripts::forget_empty(m);
            let main = transcripts::main(&kept, transcripts::choice(m, *stream));
            json!({ "media": media, "stream": stream, "transcript": main.map(|k| &k.key) })
        }
        Request::MediaWordsSet {
            media,
            stream,
            start,
            end,
            from,
            text,
            back,
        } => {
            if !(start.is_finite() && end.is_finite() && end > start) {
                return Err(Error::usage(
                    "end must be after start, in seconds of the sound",
                ));
            }
            let (start, end) = (*start, *end);
            let m = pool_item(p, media)?;
            let kept = env.transcripts(m, *stream)?;
            let chosen = transcripts::chosen(&kept, transcripts::choice(m, *stream))
                .ok_or_else(|| Error::invalid(format!("{media} has no transcript")))?;
            let new = match (from, text, *back) {
                (None, None, true) => None,
                (Some(key), None, false) if *key == chosen.key => None,
                (Some(key), None, false) => {
                    let k = known_transcript(&kept, media, key)?;
                    let theirs = transcript::spoken(&k.speech).map_err(Error::invalid)?;
                    let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
                    Some(WordsChange {
                        start,
                        end,
                        words: transcripts::taken(&words, &theirs, start, end),
                        from: Some(key.clone()),
                    })
                }
                (None, Some(typed), false) => {
                    if typed.trim().is_empty() {
                        return Err(Error::usage(
                            "text is empty: to leave words out, use media.leave_out",
                        ));
                    }
                    let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
                    let replaced: Vec<transcript::Word> = words
                        .into_iter()
                        .filter(|w| {
                            let middle = (w.start + w.end) / 2.0;
                            start <= middle && middle < end
                        })
                        .collect();
                    Some(WordsChange {
                        start,
                        end,
                        words: transcripts::typed(typed, &replaced, start, end),
                        from: None,
                    })
                }
                _ => return Err(Error::usage("give one of from, text or back")),
            };
            let m = pool_item_mut(p, media)?;
            let choice = transcripts::choice_mut(m, *stream);
            transcripts::put(choice, start, end, new);
            let changes = choice.changes.len();
            transcripts::forget_empty(m);
            json!({ "media": media, "stream": stream, "changes": changes })
        }
        Request::EditAppend {
            source: src,
            keep_marks,
            across,
        } => {
            let sources = resolve_sources(p, src, env)?;
            let lead = src.lead.unwrap_or(0);
            let ids = by_parts(p, &sources, false, |p| {
                ops::append_block(p, &sources, lead, *across)
            })?;
            if !keep_marks {
                p.marks = Default::default();
            }
            clip_ids(&ids)
        }
        Request::EditSmartInsert {
            source: src,
            playhead: at,
            use_marks,
        } => {
            let at = resolve(p, at, playhead)?;
            let sources = resolve_sources(p, src, env)?;
            let lead = src.lead.unwrap_or(0);
            let marked = *use_marks && marked_any(&p.marks);
            let mut start = 0;
            let ids = by_parts(p, &sources, marked, |p| {
                if marked {
                    let (at, sources) = ops::marked_start(p, &sources, at, None);
                    start = at;
                    ops::insert_at_block(p, &sources, at, lead, false)
                } else {
                    start = ops::nearest_edit(p, at);
                    ops::smart_insert_block(p, &sources, at, lead)
                }
            })?;
            if *use_marks {
                p.marks = Default::default();
            }
            let edit = ids
                .iter()
                .filter_map(|id| p.clip(id))
                .map(|c| c.start - lead.max(0))
                .min()
                .unwrap_or(start);
            let mut v = clip_ids(&ids);
            v["at"] = json!(edit);
            v
        }
        Request::EditInsert {
            source: src,
            at,
            use_marks,
            gap,
            across,
        } => {
            if *gap && *across {
                return Err(Error::usage("give `gap` or `across`, not both"));
            }
            let at = resolve(p, at, playhead)?;
            let sources = resolve_sources(p, src, env)?;
            let ids = by_parts(p, &sources, *use_marks, |p| {
                let (at, sources) = match use_marks {
                    true => ops::marked_start(p, &sources, at, None),
                    false => (at, sources.clone()),
                };
                match across {
                    true => ops::insert_across(p, &sources, at),
                    false => ops::insert_at_block(p, &sources, at, 0, *gap),
                }
            })?;
            if *use_marks {
                p.marks = Default::default();
            }
            clip_ids(&ids)
        }
        Request::EditFitToFill { source: src, at } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let span = p.marks.span();
            let marked = span.mark_in.is_some() && span.mark_out.is_some();
            let at = if marked {
                at.unwrap_or(0)
            } else {
                need(at, "at")?
            };
            let mut sources = resolve_sources(p, src, env)?;
            ops::parts::for_fill(&mut sources);
            let ids = by_parts(p, &sources, true, |p| {
                ops::fit_to_fill_block(p, &sources, at)
            })?;
            p.marks = Default::default();
            clip_ids(&ids)
        }
        Request::EditReplaceClip {
            source: src,
            at,
            source_at,
        } => {
            if src.media.is_empty()
                || src.tape
                || src.compound.is_some()
                || src.generator.is_some()
                || src.adjustment
                || src.range.is_some()
            {
                return Err(Error::usage(
                    "Replace takes `media` and `source_at`, with no range",
                ));
            }
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let at = need(at, "at")?;
            let fixed = !env.create_tracks_on_edit();
            let mut s = source_rows(p, src, fixed, source(p, src)?)?;
            s.parts = None;
            let media = p.pooled(&src.media).expect("source finds it");
            let whole = (0, p.clip_frames(media));
            let frame = media_context(p, media, None).resolve(source_at)?;
            if !(whole.0..whole.1).contains(&frame) {
                return Err(Error::invalid("source_at is outside the media"));
            }
            let ((aligned, _), _) = p.on_timeline(media, (frame, frame + 1));
            let ((lo, hi), phase) = p.on_timeline(media, whole);
            s.range = (lo, hi.min(p.media_limit(media)));
            s.phase = phase;
            let ids = ops::replace_clip(p, &s, at, aligned)?;
            clip_ids(&ids)
        }
        Request::EditOverwrite {
            source: src,
            at,
            use_marks,
            layered,
        } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let sources = resolve_sources(p, src, env)?;
            let marked = *use_marks && marked_any(&p.marks);
            let at = if marked {
                at.unwrap_or(0)
            } else {
                need(at, "at")?
            };
            let before = layered.then(|| ops::layers::before(p));
            let ids = by_parts(p, &sources, *use_marks, |p| {
                ops::overwrite_block(p, &sources, at)
            })?;
            if let Some(before) = before {
                ops::layers::lift(p, before, &ids);
            }
            if *use_marks {
                p.marks = Default::default();
            }
            clip_ids(&ids)
        }
        Request::EditPlaceOnTop {
            source: src,
            at,
            use_marks,
            to_edit,
        } => {
            if src.track.is_some() {
                return Err(Error::usage(
                    "Place On Top picks its own track; leave out `track`",
                ));
            }
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let sources = resolve_sources(p, src, env)?;
            let marked = *use_marks && marked_any(&p.marks);
            let at = if marked {
                at.unwrap_or(0)
            } else {
                need(at, "at")?
            };
            let mut track = None;
            let ids = by_parts(p, &sources, *use_marks, |p| {
                let (ids, on) = ops::place_on_top_block(p, &sources, at, src.lead, *to_edit)?;
                track = Some(on);
                Ok(ids)
            })?;
            if *use_marks {
                p.marks = Default::default();
            }
            let mut v = clip_ids(&ids);
            v["track"] = json!(track);
            v
        }
        Request::EditCloseUp { at, zoom, download } => {
            let zoom = zoom.unwrap_or(ops::close_up::FACE_ZOOM);
            if !(1.0..=100.0).contains(&zoom) {
                return Err(Error::usage("zoom (--zoom) is from 1 to 100"));
            }
            let at = close_up_at(p, at.as_ref(), playhead)?;
            match ops::close_up::target(p, at)? {
                Some(clip) => {
                    let framing = close_up_framing(env, p, &clip, zoom, *download)?;
                    let placed = ops::close_up(p, clip, framing)?;
                    json!({
                        "clip": placed.clip,
                        "track": placed.track,
                        "reference": placed.reference,
                        "playhead": placed.playhead,
                    })
                }
                None => json!({}),
            }
        }
        Request::EditSourceOverwrite {
            source: src,
            at,
            group,
            keep_marks,
            grid,
        } => {
            if src.track.is_some() {
                return Err(Error::usage(
                    "Source Overwrite picks its own track; leave out `track`",
                ));
            }
            if *grid && src.range.is_none() {
                return Err(Error::usage("`grid` needs `range`"));
            }
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let sources: Vec<(Source, Option<(i64, i64)>)> = if src.tape {
                tape_sources(p, src)?
                    .into_iter()
                    .map(|s| (s, None))
                    .collect()
            } else {
                let own = match p.pooled(&src.media) {
                    Some(m) if src.generator.is_none() && !src.adjustment => {
                        Some(marked(p, m, src)?)
                    }
                    _ => None,
                };
                vec![(decomposing(source(p, src)?, env), own)]
            };
            routed(src, sources.iter().map(|(s, _)| s))?;
            let mut landed = Vec::with_capacity(sources.len());
            for (s, own) in &sources {
                let marks = match s.compound.as_deref().and_then(|id| p.source_compound(id)) {
                    Some(k) => Some(p.compound_sheet(k).marks),
                    None => p.media(&s.media).map(|m| &m.marks),
                };
                let marked =
                    src.tape || src.range.is_some() || marks.is_some_and(|m| !m.is_empty());
                let lining = match (*grid, marked) {
                    (true, _) => ops::SourceLining::Grid,
                    (false, true) => ops::SourceLining::Marked,
                    (false, false) => ops::SourceLining::Playhead,
                };
                landed.push(ops::source_overwrite(p, s, *own, lining, at, *group)?);
            }
            if !keep_marks {
                p.marks = Default::default();
            }
            let placed = landed
                .pop()
                .ok_or_else(|| Error::invalid("nothing to edit in"))?;
            json!({
                "clip": placed.clip,
                "track": placed.track,
                "reference": placed.reference,
                "playhead": placed.playhead,
            })
        }
        Request::EditRippleOverwrite {
            source: src,
            at,
            use_marks,
            keep_marks,
        } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let sources = resolve_sources(p, src, env)?;
            let span = p.marks.span();
            let marked = *use_marks && span.mark_in.is_some() && span.mark_out.is_some();
            let at = if marked {
                at.unwrap_or(0)
            } else {
                need(at, "at")?
            };
            let lead = src.lead.unwrap_or(0);
            let ids = by_parts(p, &sources, *use_marks, |p| {
                ops::ripple_overwrite_block(p, &sources, at, lead)
            })?;
            if *use_marks && !keep_marks {
                p.marks = Default::default();
            }
            clip_ids(&ids)
        }
        Request::EditSplit { at, clips, alone } => {
            let points = at
                .to_vec()
                .iter()
                .map(|t| resolve(p, t, playhead))
                .collect::<Result<Vec<_>>>()?;
            let selected = resolve_clips(p, clips, playhead)?;
            let created =
                ops::linked::apart(p, *alone, &selected, |p| ops::split(p, &points, &selected))?;
            json!({ "created": created })
        }
        Request::EditJoin { at, clips } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let selected = resolve_clips(p, clips, playhead)?;
            json!({ "joined": ops::join(p, at, &selected)? })
        }
        Request::EditDissolve {
            at,
            track,
            clips,
            length,
            align,
            before,
            after,
            picture,
            sound,
            all,
            transition,
            download,
        } => {
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead.unwrap_or(0),
            };
            let frames = |t: &TimeSpec| ctx(p, playhead).duration(t);
            let shape = match (before, after) {
                (None, None) => ops::Shape::Length(
                    match length {
                        Some(l) => frames(l)?,
                        None => ops::default_transition_length(p, transition),
                    },
                    *align,
                ),
                (Some(b), Some(a)) if length.is_none() && *align == ops::Align::default() => {
                    let (b, a) = (frames(b)?, frames(a)?);
                    if b < 0 || a < 0 {
                        return Err(Error::invalid("a dissolve's sides can't be negative"));
                    }
                    ops::Shape::Sides(b, a)
                }
                _ => {
                    return Err(Error::usage(
                        "give a dissolve `before` and `after` together, without `length` and `align`",
                    ));
                }
            };
            let total = match shape {
                ops::Shape::Length(f, _) => f,
                ops::Shape::Sides(b, a) => b + a,
            };
            if total < 1 {
                return Err(Error::invalid("a dissolve lasts a frame at least"));
            }
            let made = if clips.is_empty() {
                let track = track.as_deref().unwrap_or(ops::MAIN);
                ops::dissolve(p, track, at, shape, *picture, *sound, *all, transition)?
            } else if track.is_some() || *all {
                return Err(Error::usage(
                    "dissolves on `clips` go on their own edits; leave out `track` and `all`",
                ));
            } else {
                let ids = resolve_clips(p, clips, playhead)?;
                ops::dissolve_clips(p, &ids, shape, *picture, *sound, transition)?
            };
            if *download && !dry_run {
                ready_smooth(env, transition)?;
            }
            json!({ "transitions": made })
        }
        Request::EditTransition {
            at,
            track,
            transition,
            download,
        } => {
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead.unwrap_or(0),
            };
            let track = track.as_deref().unwrap_or(ops::MAIN);
            let made = ops::set_transition(p, track, at, transition)?;
            if *download && !dry_run {
                ready_smooth(env, transition)?;
            }
            json!({ "transition": made })
        }
        Request::EditRemoveTransition {
            at,
            track,
            picture,
            sound,
            all,
        } => {
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead.unwrap_or(0),
            };
            let track = track.as_deref().unwrap_or(ops::MAIN);
            json!({ "removed": ops::to_cut(p, track, at, *picture, *sound, *all)? })
        }
        Request::EditDelete {
            clips,
            lift,
            alone,
            across,
        } => {
            let ids = (clips.to_vec().iter())
                .map(|r| resolve_any_clip(p, r, playhead))
                .collect::<Result<Vec<_>>>()?;
            let first = ops::first_start(p, &ids, *alone);
            let held = *across && ops::position_held(p);
            let taken =
                ops::linked::apart(p, *alone, &ids, |p| ops::delete(p, &ids, *lift, *across))?;
            match across {
                true => deleted_playhead(playhead, &taken, held),
                false => moved(playhead, |t| ops::back_by(t, &taken, first)),
            }
        }
        Request::EditDeleteRange {
            range,
            lift,
            across,
        } => {
            let (a, b) = ctx(p, playhead).range(range)?;
            let ripple = !*lift && (*across || p.settings.ripple_on);
            ops::delete_range(p, a, b, ripple)?;
            if (p.marks.mark_in, p.marks.mark_out) == (Some(a), Some(b)) {
                p.marks.mark_in = None;
                p.marks.mark_out = None;
            }
            match ripple {
                true => past_cuts(playhead, &[(a, b)]),
                false => Value::Null,
            }
        }
        Request::EditCloseGap { at } => {
            let at = resolve(p, at, playhead)?;
            let gap = ops::close_gap(p, at)?;
            past_cuts(playhead, &[gap])
        }
        Request::EditRippleGap {
            track,
            at,
            edge,
            by,
        } => {
            let at = resolve(p, at, playhead)?;
            let by = length(p, by)?;
            ops::ripple_gap(p, track, at, *edge, by)?;
            Value::Null
        }
        Request::EditDeleteGaps {} => {
            let gaps = ops::delete_gaps(p)?;
            past_cuts(playhead, &gaps)
        }
        Request::EditMove {
            clips,
            to,
            mode,
            track,
            alone,
            gap,
        } => {
            if *gap && *mode == ops::MoveMode::Insert {
                return Err(Error::usage(
                    "edit.move takes `gap` only with the overwrite mode",
                ));
            }
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let to = resolve(p, to, playhead)?;
            ops::linked::apart(p, *alone, &ids, |p| {
                ops::move_clips(p, &ids, to, *mode, track.as_deref(), *gap)
            })?;
            Value::Null
        }
        Request::EditNudge {
            clips,
            by,
            attached,
            alone,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let by = length(p, by)?;
            ops::linked::apart(p, *alone, &ids, |p| ops::nudge(p, &ids, by, *attached))?;
            Value::Null
        }
        Request::EditRaise { clip, at, keep_row } => {
            let id = resolve_any_clip(p, clip, playhead)?;
            let at = at.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            json!({ "track": ops::layers::raise(p, &id, at, *keep_row)? })
        }
        Request::EditFlattenLayers {} => json!({ "tracks": ops::layers::flatten(p)? }),
        Request::EditReplace { clip, onto } => {
            let id = resolve_clip(p, clip, playhead)?;
            let onto = resolve_clip(p, onto, playhead)?;
            ops::move_replace(p, &id, &onto)?;
            Value::Null
        }
        Request::EditTrim {
            clip,
            edge,
            by,
            to,
            ripple,
            alone,
            across,
            with,
            layered,
        } => {
            if !*across && !with.is_empty() {
                return Err(Error::usage("edit.trim takes `with` only with `across`"));
            }
            if *across && *ripple == Some(false) {
                return Err(Error::usage(
                    "edit.trim cannot take `across` with `ripple` false",
                ));
            }
            let id = resolve_clip(p, clip, playhead)?;
            let c = p.clip(&id).expect("resolved").clone();
            let edge_at = match edge {
                Edge::Head => c.start,
                Edge::Tail => c.end(),
            };
            let delta = match (by, to) {
                (Some(by), None) => length(p, by)?,
                (None, Some(to)) => ctx(p, playhead).resolve_from(to, edge_at)? - edge_at,
                _ => return Err(Error::usage("edit.trim needs exactly one of `by` and `to`")),
            };
            let mut edges = vec![(id.clone(), *edge)];
            for w in with {
                edges.push((resolve_clip(p, &w.clip, playhead)?, w.edge));
            }
            let ids: Vec<String> = edges.iter().map(|(x, _)| x.clone()).collect();
            let shift = match edge {
                Edge::Head => -delta,
                Edge::Tail => delta,
            };
            let before = layered.then(|| ops::layers::before(p));
            ops::linked::apart(p, *alone, &ids, |p| match across {
                true => ops::trim_across(p, &edges, shift),
                false => ops::trim(p, &id, *edge, delta, *ripple),
            })?;
            if let Some(before) = before {
                ops::layers::trimmed(p, before);
            }
            Value::Null
        }
        Request::EditRoll {
            clip,
            edge,
            by,
            alone,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let delta = length(p, by)?;
            let near = ops::linked::touching(p, &id);
            ops::linked::apart(p, *alone, &near, |p| ops::roll(p, &id, *edge, delta))?;
            Value::Null
        }
        Request::TakeCreate { clip } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::takes::create(p, &id)?;
            Value::Null
        }
        Request::TakeAdd {
            clip,
            media,
            compound,
            range,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let params: SourceParams = serde_json::from_value(json!({
                "media": media,
                "compound": compound,
                "range": range,
            }))
            .map_err(|e| Error::usage(e.to_string()))?;
            let src = source(p, &params)?;
            let n = ops::takes::add(p, &id, &src)?;
            json!({ "take": n })
        }
        Request::TakeSelect { clip, take } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::takes::select(p, &id, *take)?;
            Value::Null
        }
        Request::TakeRemove { clip, take } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::takes::remove(p, &id, *take)?;
            Value::Null
        }
        Request::TakeSlip { clip, take, by } => {
            let id = resolve_clip(p, clip, playhead)?;
            let n = match take {
                Some(n) => *n,
                None => p
                    .clip(&id)
                    .and_then(|c| c.takes.as_ref())
                    .map_or(0, |t| t.current),
            };
            let delta = length(p, by)?;
            ops::takes::slip(p, &id, n, delta)?;
            Value::Null
        }
        Request::TakeRipple { clip, on } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::takes::set_ripple(p, &id, *on)?;
            Value::Null
        }
        Request::TakeFinalize { clip } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::takes::finalize(p, &id)?;
            Value::Null
        }
        Request::EditSlip { clip, by, alone } => {
            let id = resolve_clip(p, clip, playhead)?;
            let delta = length(p, by)?;
            let one = [id.clone()];
            ops::linked::apart(p, *alone, &one, |p| ops::slip(p, &id, delta))?;
            Value::Null
        }
        Request::EditSlide {
            clips,
            by,
            alone,
            attached,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let delta = length(p, by)?;
            let near: Vec<String> = (ids.iter())
                .flat_map(|id| ops::linked::touching(p, id))
                .collect();
            ops::linked::apart(p, *alone, &near, |p| ops::slide(p, &ids, delta, *attached))?;
            Value::Null
        }
        Request::EditRippleDeleteSilence {
            clips,
            parts: given,
            detect,
            threshold_db,
            speech_threshold,
            min_speech,
            pre_head,
            post_tail,
            min,
            cross_fade,
            download,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let parts = match given {
                Some(given) => given_parts(p, given, &ids, playhead)?,
                None => {
                    let settings = silence_settings(
                        p,
                        *detect,
                        *threshold_db,
                        pre_head.as_ref(),
                        post_tail.as_ref(),
                        min.as_ref(),
                    )?;
                    let speech = speech_settings(p, *detect, *speech_threshold, min_speech)?;
                    let mut parts = Vec::new();
                    for id in &ops::linked::sounds(p, &ids) {
                        let c = p.clip(id).expect("resolved");
                        if c.is_block() || c.is_frozen() {
                            continue;
                        }
                        let found = silent_parts(
                            p,
                            env,
                            &Target::Clip(c),
                            &settings,
                            speech.as_ref(),
                            *download,
                        )?;
                        if !found.is_empty() {
                            parts.push((id.clone(), found));
                        }
                    }
                    parts
                }
            };
            let (fps, start, drop) = (p.fps(), p.start_tc(), p.counts_drop_frame());
            let tc = move |f: i64| crate::time::format_timecode(f, fps, start, drop);
            let removed: Vec<Value> = parts
                .iter()
                .flat_map(|(id, spans)| spans.iter().map(move |&(a, b)| (id, a, b)))
                .map(|(id, a, b)| {
                    json!({
                        "clip": id, "start": a, "end": b,
                        "start_tc": tc(a), "end_tc": tc(b),
                    })
                })
                .collect();
            let frames: i64 = parts
                .iter()
                .flat_map(|(_, spans)| spans.iter().map(|(a, b)| b - a))
                .sum();
            let joins = ops::remove_parts(p, &parts)?;
            let faded = if *cross_fade {
                ops::cross_fade_joins(p, &joins).len()
            } else {
                0
            };
            json!({ "removed": removed, "frames": frames, "cross_fades": faded })
        }
        Request::EditDetectSceneCuts { clips, threshold } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let (fps, start, drop) = (p.fps(), p.start_tc(), p.counts_drop_frame());
            let tc = move |f: i64| crate::time::format_timecode(f, fps, start, drop);
            let mut cuts = Vec::new();
            let mut created = Vec::new();
            for id in &ids {
                let c = p.clip(id).expect("resolved");
                if c.is_block() || c.is_frozen() {
                    continue;
                }
                let found = scene_cuts(p, env, &Target::Clip(c), *threshold)?;
                cuts.extend(found.iter().map(
                    |&(f, score)| json!({ "clip": id, "frame": f, "tc": tc(f), "score": score }),
                ));
                let at: Vec<i64> = found.iter().map(|c| c.0).collect();
                created.extend(ops::split_clip(p, id, &at)?);
            }
            json!({ "cuts": cuts, "created": created })
        }
        Request::EditAudioRoll { clip, edge, by } => {
            let id = resolve_clip(p, clip, playhead)?;
            let delta = length(p, by)?;
            ops::audio_roll(p, &id, *edge, delta)?;
            Value::Null
        }
        Request::EditResync { clip, how, at, gap } => {
            let id = match clip {
                Some(_) if at.is_some() => {
                    return Err(Error::usage("edit.resync takes `clip` or `at`, not both"));
                }
                Some(c) => resolve_clip(p, c, playhead)?,
                None if *how == crate::request::Resync::Timecode => {
                    let at = speed_at(p, at.as_ref(), playhead, "edit.resync")?;
                    ops::linked::timecode_target(p, &[], at)?
                }
                None => return Err(Error::usage("edit.resync needs `clip` for this `how`")),
            };
            ops::linked::resync(p, &id, *how, *gap)?;
            json!({ "clip": id })
        }
        Request::ClipLink { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::linked::link(p, &ids)?;
            Value::Null
        }
        Request::ClipUnlink { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::linked::unlink(p, &ids)?;
            Value::Null
        }
        Request::EditTrimToPlayhead {
            edge,
            at,
            clips,
            ripple,
            across,
        } => {
            let at = resolve(p, at, playhead)?;
            let ids = resolve_clips(p, clips, playhead)?;
            match across {
                true => match ops::trim_to_across(p, *edge, at, &ids, *ripple == Some(true))? {
                    Some(to) => json!({ "playhead": to }),
                    None => Value::Null,
                },
                false => {
                    ops::trim_to(p, *edge, at, &ids, *ripple)?;
                    Value::Null
                }
            }
        }
        Request::EditRollToPlayhead {
            edge,
            at,
            clips,
            alone,
        } => {
            let at = resolve(p, at, playhead)?;
            let ids = resolve_clips(p, clips, playhead)?;
            let near: Vec<String> = ids
                .iter()
                .flat_map(|id| ops::linked::touching(p, id))
                .filter(|x| p.find_clip(x).is_some_and(|(ti, _)| !p.tracks[ti].locked))
                .collect();
            ops::linked::apart(p, *alone, &near, |p| ops::roll_to(p, *edge, at, &ids))?;
            Value::Null
        }
        Request::EditChangeDuration {
            clips,
            duration,
            ripple,
            extend,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let ripple = Some(ripple.unwrap_or(true));
            if matches!(duration, TimeSpec::Keyword(crate::time::Keyword::End)) {
                ops::extend_to_media_end(p, &ids, ripple)?;
            } else {
                let frames = length(p, duration)?;
                ops::change_duration(p, &ids, frames, ripple, *extend)?;
            }
            Value::Null
        }
        Request::EditChangeSpeed {
            clips,
            speed,
            ripple,
            at,
            keyframes,
            download,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            ops::change_speed(
                p,
                &ids,
                *speed,
                (ops::Refit::of(p, *ripple), at),
                *keyframes,
            )?;
            if *download && !dry_run {
                ready_retimes(env, p, &ids)?;
            }
            Value::Null
        }
        Request::SpeedSet {
            clips,
            at,
            speed,
            ripple,
            overwrite,
            download,
        } => {
            if *overwrite && *ripple == Some(true) {
                return Err(Error::usage(
                    "speed.set cannot take `overwrite` with `ripple` true",
                ));
            }
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = speed_at(p, at.as_ref(), playhead, "speed.set")?;
            let fit = match overwrite {
                true => ops::Refit::Overwrite,
                false => ops::Refit::of(p, *ripple),
            };
            ops::speed::set(p, &ids, at, *speed, fit)?;
            if *download && !dry_run {
                ready_retimes(env, p, &ids)?;
            }
            Value::Null
        }
        Request::SpeedFreeze { clips, at, ripple } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = speed_at(p, at.as_ref(), playhead, "speed.freeze")?;
            ops::speed::freeze(p, &ids, at, *ripple)?;
            Value::Null
        }
        Request::SpeedReverse {
            clips,
            at,
            backward,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = speed_at(p, at.as_ref(), playhead, "speed.reverse")?;
            ops::speed::reverse(p, &ids, at, *backward)?;
            Value::Null
        }
        Request::SpeedEase { clips, at, ease } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = speed_at(p, at.as_ref(), playhead, "speed.ease")?;
            ops::speed::ease(p, &ids, at, *ease)?;
            Value::Null
        }
        Request::SpeedMove {
            clips,
            at,
            to,
            slide,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = resolve(p, at, playhead)?;
            let to = resolve(p, to, playhead)?;
            ops::speed::move_keyframe(p, &ids, at, to, *slide)?;
            Value::Null
        }
        Request::SpeedClear { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::speed::clear(p, &ids)?;
            Value::Null
        }
        Request::ClipSet {
            clips,
            enabled,
            muted,
            gain_db,
            gain_by,
            pan,
            pan_on,
            equalizer,
            dialogue_leveler,
            compressor,
            noise_reduction,
            reverb,
            fade_in,
            fade_out,
            at,
            name,
            color,
            voice_isolation,
            voice_isolation_on,
            retime,
            render_cache,
            elastic_wave,
            channel,
            download,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let or_none =
                |v: &Option<String>| v.as_ref().map(|v| (!v.is_empty()).then(|| v.clone()));
            let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
            if ops::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
                env.voice_isolation(*download)?;
            }
            let props = ClipProps {
                enabled: *enabled,
                muted: *muted,
                gain_db: *gain_db,
                gain_by: *gain_by,
                pan: *pan,
                pan_on: *pan_on,
                equalizer: equalizer.clone(),
                dialogue_leveler: dialogue_leveler.clone(),
                compressor: compressor.clone(),
                noise_reduction: noise_reduction.clone(),
                reverb: reverb.clone(),
                fade_in: *fade_in,
                fade_out: *fade_out,
                at,
                name: or_none(name),
                color: or_none(color),
                voice_isolation,
                voice_isolation_on: *voice_isolation_on,
                retime: *retime,
                render_cache: *render_cache,
                elastic_wave: *elastic_wave,
                channel: *channel,
            };
            ops::set_clips(p, &ids, &props)?;
            if retime.is_some() && *download && !dry_run {
                ready_retimes(env, p, &ids)?;
            }
            Value::Null
        }
        Request::ClipFadeToPlayhead { clips, fade, at } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead.ok_or_else(|| Error::usage("clip.fade_to_playhead needs `at`"))?,
            };
            json!({ "clips": ops::fades::to_playhead(p, &ids, *fade, at)? })
        }
        Request::ClipBatchFades {
            clips,
            fade_in,
            fade_out,
            cross_fade,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            json!(ops::fades::batch(
                p,
                &ids,
                *fade_in,
                *fade_out,
                *cross_fade
            )?)
        }
        Request::ClipPasteAttributes {
            clips,
            from,
            copied,
            attributes,
            keyframes,
            ripple,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let source: Vec<Clip> = match (from, copied) {
                (Some(r), None) => {
                    let id = resolve_clip(p, r, playhead)?;
                    std::iter::once(id.clone())
                        .chain(p.tied(&id))
                        .filter_map(|x| p.clip(&x).cloned())
                        .collect()
                }
                (None, Some(t)) => ops::attributes::source(t),
                (None, None) => return Err(Error::invalid("no clip is copied")),
                (Some(_), Some(_)) => {
                    return Err(Error::usage("give `from` or `copied`, not both"));
                }
            };
            ops::attributes::paste(p, &source, &ids, attributes, *keyframes, *ripple)?;
            Value::Null
        }
        Request::ClipRemoveAttributes {
            clips,
            attributes,
            ripple,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::attributes::remove(p, &ids, attributes, *ripple)?;
            Value::Null
        }
        Request::ClipNormalize {
            clips,
            mode,
            target,
            peak_limit,
            relative,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let ids = ops::linked::sounds(p, &ids);
            if ids.is_empty() {
                return Err(Error::usage("clip.normalize needs at least one clip"));
            }
            let (target, limit) = ops::normalize::checked(*mode, *target, *peak_limit)?;
            let mut measured = Vec::new();
            for id in &ids {
                let plan = crate::render::sound_alone(p, id)?;
                let gain_db = p
                    .clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .map_or(0.0, |a| a.top_db());
                let loudness = env.loudness(&plan)?;
                measured.push(ops::normalize::Measured {
                    id: id.clone(),
                    gain_db,
                    level: ops::normalize::level(*mode, &loudness),
                    peak: loudness.true_peak.is_finite().then_some(loudness.true_peak),
                });
            }
            let mut out = Vec::new();
            for n in ops::normalize::gains(&measured, target, limit, *relative) {
                let (ti, ci) = p
                    .find_clip(&n.id)
                    .ok_or_else(|| Error::not_found(format!("no clip {}", n.id)))?;
                match p.tracks[ti].clips[ci].audio.as_mut() {
                    Some(a) if a.is_keyed() => a.raise(n.gain_db - n.from_db),
                    Some(a) => a.gain_db = n.gain_db,
                    None => return Err(Error::invalid(format!("{} has no audio", n.id))),
                }
                out.push(json!({
                    "clip": n.id, "level": n.level, "from_db": n.from_db,
                    "gain_db": n.gain_db, "held": n.held, "limited": n.limited,
                }));
            }
            json!({ "target": target, "peak_limit": limit, "clips": out })
        }
        Request::KeyframesAdd {
            clips,
            param,
            at,
            value,
            ease,
        } => {
            let ids = key_holders(p, &clips.to_vec(), playhead, *param)?;
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead
                    .ok_or_else(|| Error::usage("keyframes.add needs `at` (no playhead)"))?,
            };
            let added = ops::keyframes::on_line(p, &ids, *param, |p, param| {
                ops::keyframes::add(p, &ids, param, at, *value, *ease)
            })?;
            let added: Vec<Value> = added
                .into_iter()
                .map(|(clip, frame)| json!({ "clip": clip, "frame": frame }))
                .collect();
            json!({ "at": at, "clips": added })
        }
        Request::KeyframesAddAudio { clips, at } => {
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead
                    .ok_or_else(|| Error::usage("keyframes.add_audio needs `at` (no playhead)"))?,
            };
            let ids = audio_key_holders(p, clips, playhead, at)?;
            let added = match ids.is_empty() {
                true => Vec::new(),
                false => {
                    ops::keyframes::add(p, &ids, crate::request::KeyParam::Volume, at, None, None)?
                }
            };
            let added: Vec<Value> = added
                .into_iter()
                .map(|(clip, frame)| json!({ "clip": clip, "frame": frame }))
                .collect();
            json!({ "at": at, "clips": added })
        }
        Request::KeyframesSet {
            target,
            value,
            by,
            ease,
            flat,
            smooth,
            in_handle,
            out_handle,
        } => {
            let (ids, pick) = keyframe_target(p, target, playhead)?;
            let change = ops::keyframes::KeyChange {
                value: *value,
                by: *by,
                ease: *ease,
                tilt: *flat == Some(false),
                smooth: *smooth,
                in_handle: *in_handle,
                out_handle: *out_handle,
            };
            ops::keyframes::on_line(p, &ids, target.param, |p, param| {
                ops::keyframes::set(p, &ids, param, &pick, &change)
            })?;
            Value::Null
        }
        Request::KeyframesMove { target, by, to } => {
            let (ids, pick) = keyframe_target(p, target, playhead)?;
            let to = to.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            ops::keyframes::on_line(p, &ids, target.param, |p, param| {
                ops::keyframes::shift(p, &ids, param, &pick, *by, to)
            })?;
            Value::Null
        }
        Request::KeyframesRemove { target } => {
            let (ids, pick) = keyframe_target(p, target, playhead)?;
            ops::keyframes::on_line(p, &ids, target.param, |p, param| {
                ops::keyframes::remove(p, &ids, param, &pick)
            })?;
            Value::Null
        }
        Request::KeyframesCut { clip, keys } => {
            let id = resolve_holder(p, clip, playhead)?;
            let picks = ops::keyframes::chosen(p, &id, keys.as_deref())?;
            let copied = ops::keyframes::copy(p, &id, &picks)?;
            let one = std::slice::from_ref(&id);
            for (param, frames) in picks {
                let pick = ops::keyframes::Pick {
                    frames: Some(frames),
                    at: None,
                };
                ops::keyframes::on_line(p, one, param, |p, param| {
                    ops::keyframes::remove(p, one, param, &pick)
                })?;
            }
            json!({ "clip": id, "keyframes": copied })
        }
        Request::KeyframesReverse { clip, keys } => {
            let id = resolve_holder(p, clip, playhead)?;
            let picks = ops::keyframes::chosen(p, &id, keys.as_deref())?;
            json!({ "clip": id, "keyframes": ops::keyframes::reverse(p, &id, &picks)? })
        }
        Request::KeyframesScale {
            clip,
            keys,
            time,
            value,
        } => {
            let id = resolve_holder(p, clip, playhead)?;
            let picks = ops::keyframes::chosen(p, &id, keys.as_deref())?;
            let scaled = ops::keyframes::scale(p, &id, &picks, *time, *value)?;
            json!({ "clip": id, "keyframes": scaled })
        }
        Request::KeyframesStep { clip, keys, step } => {
            let shape = ops::keyframes::Shape::Step(step.step());
            shaped_keys(
                p,
                resolve_holder(p, clip, playhead)?,
                keys.as_deref(),
                shape,
            )?
        }
        Request::KeyframesLoop {
            clip,
            keys,
            loop_type,
        } => {
            let shape = ops::keyframes::Shape::Repeat(loop_type.repeat());
            shaped_keys(
                p,
                resolve_holder(p, clip, playhead)?,
                keys.as_deref(),
                shape,
            )?
        }
        Request::KeyframesPaste {
            clips,
            at,
            keyframes,
        } => {
            let keys = keyframes.as_ref().ok_or_else(|| {
                Error::usage("keyframes.paste needs `keyframes` (the GUI pastes its clipboard)")
            })?;
            let ids = resolve_holders(p, &clips.to_vec(), playhead)?;
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            json!({ "at": at, "keyframes": ops::keyframes::paste(p, &ids, at, keys)? })
        }
        Request::EditCut {
            clips,
            range,
            cues,
            lift,
            across,
            auto_select,
        } => match (clips, range, cues) {
            (Some(clips), None, None) => {
                let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
                let copied = ops::copy_clips(p, &ids)?;
                let compounds = ops::compound::copied_compounds(p, &copied);
                let held = *across && ops::position_held(p);
                let taken = ops::delete(p, &ids, *lift, *across)?;
                let mut out = copied_json(p, copied, compounds);
                let to = match across {
                    true => deleted_playhead(playhead, &taken, held),
                    false => moved(playhead, |t| ops::back_by(t, &taken, 0)),
                };
                if let Some(to) = to.get("playhead") {
                    out["playhead"] = to.clone();
                }
                out
            }
            (None, Some(range), None) => {
                let (a, b) = ctx(p, playhead).range(range)?;
                let copied = ops::copy_range_on(p, a, b, *auto_select)?;
                let compounds = ops::compound::copied_compounds(p, &copied);
                let held = *across && !*lift && ops::position_held(p);
                let ripple = *across && !*lift && !held;
                ops::delete_range_on(p, a, b, ripple, *auto_select)?;
                let mut out = copied_json(p, copied, compounds);
                if *across
                    && !*lift
                    && let Some(to) = deleted_playhead(playhead, &[(a, b)], held).get("playhead")
                {
                    out["playhead"] = to.clone();
                }
                out
            }
            (None, None, Some(cues)) => {
                let ids = resolve_cues(p, &cues.to_vec(), playhead)?;
                let copied = ops::subtitles::copy_cues(p, &ids)?;
                ops::subtitles::remove_cues(p, &ids)?;
                json!({ "cues": copied, "fps": p.fps() })
            }
            _ => return Err(Error::usage("give `clips`, `range` or `cues`")),
        },
        Request::EditPaste {
            clips,
            compounds,
            cues,
            at,
            insert,
            all_tracks,
            layered,
            across,
            duration,
            clear_marks,
            fps,
            exact_tracks,
        } => {
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            if *clear_marks {
                p.marks.mark_in = None;
                p.marks.mark_out = None;
            }
            let rates = fps.and_then(|f| ops::conform::Rates::new(f, p.fps()));
            if let Some(cues) = cues {
                if clips.is_some() || !compounds.is_empty() || *insert || duration.is_some() {
                    return Err(Error::usage(
                        "cues paste alone: without clips, insert or duration",
                    ));
                }
                let mut cues = cues.clone();
                if let Some(r) = rates {
                    ops::conform::cues(&mut cues, r);
                }
                let ids = ops::subtitles::paste_cues(p, &cues, at)?;
                return Ok(json!({ "cues": ids }));
            }
            let clips = clips.as_ref().ok_or_else(|| {
                Error::usage("edit.paste needs `clips` or `cues` (the GUI pastes its clipboard)")
            })?;
            let mut clips = clips.clone();
            ops::compound::restore_copied(p, &mut clips, compounds)?;
            if let Some(r) = rates {
                ops::conform::clips(p, &mut clips, r);
            }
            let mut clips = match duration {
                Some(d) => ops::cut_to(&clips, length(p, d)?),
                None => clips,
            };
            if !*exact_tracks && (!*insert || *across) {
                ops::auto_select_tracks(p, &mut clips);
            }
            let from_main = clips.iter().any(|c| c.track == ops::MAIN);
            let before = ops::automation::Before::of(p);
            let ids = match (*insert, from_main, *all_tracks) {
                (true, _, _) if *across => ops::paste_across(p, &clips, at)?,
                (true, true, _) => ops::paste_insert(p, &clips, at)?,
                (true, false, true) => ops::paste_open_all(p, &clips, at)?,
                _ if *layered => {
                    let before = ops::layers::before(p);
                    let ids = ops::paste(p, &clips, at)?;
                    ops::layers::lift(p, before, &ids);
                    ids
                }
                _ => ops::paste(p, &clips, at)?,
            };
            if let Some(before) = before {
                ops::automation::follow(&before, p);
                ops::automation::pasted(p, &clips, &ids);
            }
            json!({ "clips": ids })
        }
        Request::MarksSet {
            part,
            mark_in,
            out,
            duration,
        } => {
            let mut i = mark_in
                .as_ref()
                .map(|t| resolve(p, t, playhead))
                .transpose()?;
            let mut o = out.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            if let Some(d) = duration {
                let c = ctx(p, playhead);
                (i, o) = mark_duration(d, &c, i.or(p.marks.mark_in), o, &p.marks)?;
            }
            if i.is_none() && o.is_none() {
                return Err(Error::usage("marks.set needs `in`, `out` or `duration`"));
            }
            ops::set_marks(p, *part, i.map(Some), o.map(Some))?;
            marks_json(&p.marks)
        }
        Request::MarksClear { part } => {
            ops::set_marks(p, *part, Some(None), Some(None))?;
            Value::Null
        }
        Request::MarkersAdd {
            media: Some(_),
            clip: Some(_),
            ..
        } => return Err(Error::usage("give media or clip, not both")),
        Request::MarkersAdd {
            media: Some(media),
            clip: None,
            at,
            name,
            color,
            note,
            keywords,
            duration,
        } => {
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            let c = media_context(p, m, None);
            let at = c.resolve(at)?;
            let duration = duration.as_ref().map(|d| c.duration(d)).transpose()?;
            let k = ops::NewMarker {
                kept: None,
                at,
                duration: duration.unwrap_or(1),
                name: name.clone(),
                color: color.clone(),
                note: note.clone(),
                keywords: keywords.clone(),
            };
            json!({ "marker": ops::add_source_marker(p, media, k)? })
        }
        Request::MarkersAdd {
            media: None,
            clip: Some(clip),
            at,
            name,
            color,
            note,
            keywords,
            duration,
        } => {
            let at = resolve(p, at, playhead)?;
            let duration = duration.as_ref().map(|d| length(p, d)).transpose()?;
            let k = ops::NewMarker {
                kept: None,
                at,
                duration: duration.unwrap_or(1),
                name: name.clone(),
                color: color.clone(),
                note: note.clone(),
                keywords: keywords.clone(),
            };
            json!({ "marker": ops::add_clip_marker(p, clip, k)? })
        }
        Request::MarkersAdd {
            media: None,
            clip: None,
            at,
            name,
            color,
            note,
            keywords,
            duration,
        } => {
            let at = resolve(p, at, playhead)?;
            let duration = duration.as_ref().map(|d| length(p, d)).transpose()?;
            let id = ops::add_marker(
                p,
                at,
                duration.unwrap_or(1),
                name.clone(),
                color.clone(),
                note.clone(),
                keywords.clone(),
            )?;
            json!({ "marker": id })
        }
        Request::MarkersMove { marker, to } => {
            let on_source = p
                .media
                .iter()
                .find(|m| m.markers.iter().any(|k| &k.id == marker));
            let on_clip = p
                .tracks
                .iter()
                .flat_map(|t| t.every_clip())
                .find(|c| c.markers.iter().any(|k| &k.id == marker));
            let to = match (on_source, on_clip) {
                (Some(m), _) => media_context(p, m, None).resolve(to)?,
                (None, Some(c)) => {
                    let tl = resolve(p, to, playhead)?;
                    if tl < c.start || tl >= c.end() {
                        return Err(Error::invalid(format!(
                            "marker at frame {tl} is outside clip {} ({}..{})",
                            c.id,
                            c.start,
                            c.end()
                        )));
                    }
                    c.source_at(tl)
                }
                (None, None) => resolve(p, to, playhead)?,
            };
            ops::move_marker(p, marker, to)?;
            Value::Null
        }
        Request::MarkersSet {
            marker,
            name,
            color,
            note,
            keywords,
            duration,
        } => {
            let on_source = p
                .media
                .iter()
                .find(|m| m.markers.iter().any(|k| &k.id == marker));
            let duration = match (duration, on_source) {
                (Some(d), Some(m)) => Some(media_context(p, m, None).duration(d)?),
                (Some(d), None) => Some(length(p, d)?),
                (None, _) => None,
            };
            ops::set_marker(
                p,
                marker,
                name.clone(),
                color.clone(),
                note.clone(),
                keywords.clone(),
                duration,
            )?;
            Value::Null
        }
        Request::TrackSet {
            track,
            locked,
            name,
            shown,
            destination,
            language,
            style,
            look,
            muted: None,
            solo: None,
            solo_safe: None,
            exclusive: false,
            volume_db: None,
            voice_isolation: None,
            voice_isolation_on: None,
            dialogue_leveler: None,
            duck: None,
            dynamics: None,
            equalizer: None,
            pan: None,
            pan_on: None,
            format: None,
            outputs: None,
            effects_in: None,
            effects_order: None,
            trim_db: None,
            polarity: None,
            inserts: None,
            automation_armed: None,
            video_enabled: None,
            render_cache: None,
            sync_lock: None,
            auto_select: None,
            color: None,
            position_lock: None,
            monitor: None,
            adc: None,
            ..
        } if track.starts_with('S') => {
            let style = match (style, look) {
                (Some(_), Some(_)) => return Err(Error::usage("give style or look, not both")),
                (Some(s), None) => Some(ops::subtitles::checked_style(s)?),
                (None, Some(l)) => Some(crate::looks::subtitle_look(env, l)?.style),
                (None, None) => None,
            };
            let props = ops::subtitles::TrackProps {
                locked: *locked,
                name: name.as_ref().map(|n| (!n.is_empty()).then(|| n.clone())),
                shown: *shown,
                destination: *destination,
                language: language
                    .as_ref()
                    .map(|l| (!l.trim().is_empty()).then(|| l.trim().to_string())),
                style,
            };
            ops::subtitles::set_track(p, track, &props)?;
            Value::Null
        }
        Request::TrackSet { track, .. } if track.starts_with('S') => {
            return Err(Error::usage(
                "a subtitle track takes locked, name, shown, destination, language, style and look",
            ));
        }
        Request::TrackSet { shown: Some(_), .. }
        | Request::TrackSet {
            destination: Some(_),
            ..
        }
        | Request::TrackSet {
            language: Some(_), ..
        }
        | Request::TrackSet { style: Some(_), .. }
        | Request::TrackSet { look: Some(_), .. } => {
            return Err(Error::usage(
                "shown, destination, language, style and look are a subtitle track's; a title \
                 takes a look \
                 with titles.set",
            ));
        }
        Request::TrackSet {
            track,
            locked,
            muted,
            solo,
            solo_safe,
            exclusive,
            volume_db,
            voice_isolation,
            voice_isolation_on,
            dialogue_leveler,
            duck,
            dynamics,
            equalizer,
            pan,
            pan_on,
            format,
            outputs,
            effects_in,
            effects_order,
            trim_db,
            polarity,
            inserts,
            automation_armed,
            download,
            video_enabled,
            render_cache,
            name,
            sync_lock,
            auto_select,
            color,
            position_lock,
            monitor,
            adc,
            ..
        } => {
            let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
            if ops::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
                env.voice_isolation(*download)?;
            }
            let duck = match duck {
                Some(Some(set)) => {
                    let d = crate::duck::patched(p, track, set)?;
                    if d.on && !dry_run {
                        crate::duck::measure(p, track, &d, env, *download)?;
                    }
                    Some(Some(d))
                }
                Some(None) => Some(None),
                None => None,
            };
            let props = ops::TrackProps {
                locked: *locked,
                muted: *muted,
                solo: *solo,
                solo_safe: *solo_safe,
                exclusive: *exclusive,
                volume_db: *volume_db,
                voice_isolation,
                voice_isolation_on: *voice_isolation_on,
                dialogue_leveler: dialogue_leveler.clone(),
                duck,
                dynamics: dynamics.clone(),
                equalizer: equalizer.clone(),
                pan: *pan,
                pan_on: *pan_on,
                format: *format,
                effects_in: *effects_in,
                effects_order: *effects_order,
                trim_db: *trim_db,
                polarity: *polarity,
                inserts: inserts.clone(),
                automation_armed: *automation_armed,
                video_enabled: *video_enabled,
                render_cache: *render_cache,
                name: name.as_ref().map(|n| (!n.is_empty()).then(|| n.clone())),
                sync_lock: *sync_lock,
                auto_select: *auto_select,
                color: color.as_ref().map(|c| (!c.is_empty()).then(|| c.clone())),
                position_lock: *position_lock,
                monitor: *monitor,
                adc: *adc,
            };
            if let Some(o) = outputs {
                ops::buses::set_outputs(p, track, o)?;
            }
            ops::set_track(p, track, &props)?;
            Value::Null
        }
        Request::BusAdd {
            format,
            name,
            color,
        } => {
            json!({ "bus": ops::buses::add(p, *format, name.as_deref(), color.as_deref())? })
        }
        Request::BusSet {
            bus,
            name,
            format,
            volume_db,
            muted,
            outputs,
            pan,
            effects_in,
            effects_order,
            inserts,
            dynamics,
            color,
        } => {
            let props = ops::buses::BusProps {
                name: name.clone(),
                format: *format,
                volume_db: *volume_db,
                muted: *muted,
                outputs: outputs.clone(),
                pan: *pan,
                effects_in: *effects_in,
                effects_order: *effects_order,
                inserts: inserts.clone(),
                dynamics: dynamics.clone(),
                color: color.as_ref().map(|c| (!c.is_empty()).then(|| c.clone())),
            };
            ops::buses::set(p, bus, &props)?;
            Value::Null
        }
        Request::BusRemove { bus } => {
            ops::buses::remove(p, bus)?;
            Value::Null
        }
        Request::SendAdd {
            track,
            bus,
            level_db,
            pan,
            pre,
        } => {
            let props = ops::buses::SendProps {
                level_db: *level_db,
                pan: *pan,
                pre: *pre,
                mute: None,
            };
            ops::buses::add_send(p, track, bus, &props)?;
            Value::Null
        }
        Request::SendSet {
            track,
            bus,
            level_db,
            pan,
            pre,
            mute,
        } => {
            let props = ops::buses::SendProps {
                level_db: *level_db,
                pan: *pan,
                pre: *pre,
                mute: *mute,
            };
            ops::buses::set_send(p, track, bus, &props)?;
            Value::Null
        }
        Request::SendRemove { track, bus } => {
            ops::buses::remove_send(p, track, bus)?;
            Value::Null
        }
        Request::InsertAdd {
            track,
            effect,
            plugin,
            format,
            name,
            at,
        } => {
            if *effect == crate::model::InsertEffect::Plugin {
                let query = plugin
                    .as_deref()
                    .ok_or_else(|| Error::usage("give `plugin` with `effect: plugin`"))?;
                let catalog = env.audio_plugins();
                let resolved = ops::plugins::resolve(&catalog, query, *format, name.as_deref())?;
                ops::inserts::add_plugin(p, track, resolved, *at)?;
            } else {
                ops::inserts::add(p, track, *effect, *at)?;
            }
            Value::Null
        }
        Request::InsertSet {
            track,
            insert,
            on,
            effect,
            noise_reduction,
            reverb,
            plugin,
        } => {
            let change = ops::inserts::InsertChange {
                on: *on,
                effect: *effect,
                noise_reduction: noise_reduction.clone(),
                reverb: reverb.clone(),
                plugin: plugin.as_deref().cloned(),
            };
            let catalog = if *effect == Some(crate::model::InsertEffect::Plugin) {
                env.audio_plugins()
            } else {
                crate::plugins::PluginCatalog::default()
            };
            ops::inserts::set(p, track, *insert, &change, &catalog)?;
            Value::Null
        }
        Request::InsertRemove { track, insert } => {
            ops::inserts::remove(p, track, *insert)?;
            Value::Null
        }
        Request::InsertMove {
            track,
            insert,
            to_track,
            to,
            copy,
        } => {
            ops::inserts::moved(p, track, *insert, (to_track.as_deref(), *to), *copy)?;
            Value::Null
        }
        Request::AutomationButton { on, at } => {
            let on = on.unwrap_or(!p.automation_on());
            let held =
                !on && p.automation_on() && p.tracks.iter().any(|t| !t.automation.is_empty());
            let at = match held {
                true => speed_at(p, at.as_ref(), playhead, "automation.button")?,
                false => 0,
            };
            ops::automation::button(p, on, at)?;
            Value::Null
        }
        Request::AutomationAdd {
            track,
            param,
            at,
            value,
        } => {
            let at = speed_at(p, at.as_ref(), playhead, "automation.add")?;
            let point = ops::automation::add(p, track, *param, at, *value)?;
            json!({ "frame": point.frame, "value": point.value })
        }
        Request::AutomationSet {
            track,
            param,
            at,
            value,
            by,
            travel,
            to,
            shift,
        } => {
            let at = (at.to_vec().iter())
                .map(|t| resolve(p, t, playhead))
                .collect::<Result<Vec<_>>>()?;
            let change = ops::automation::Change {
                value: *value,
                lift: ops::automation::Lift::of(*by, *travel)?,
                to: to.as_ref().map(|t| resolve(p, t, playhead)).transpose()?,
                shift: *shift,
            };
            ops::automation::set(p, track, *param, &at, &change)?;
            Value::Null
        }
        Request::AutomationRemove {
            track,
            param,
            at,
            range,
            ripple,
        } => {
            if let Some(range) = range {
                if at.is_some() {
                    return Err(Error::usage("give `at` or `range`, not both"));
                }
                let span = ctx(p, playhead).range(range)?;
                match ripple {
                    true => ops::automation::close(p, track, *param, span)?,
                    false => ops::automation::erase(p, track, *param, span)?,
                }
                return Ok(Value::Null);
            }
            if *ripple {
                return Err(Error::usage("`ripple` needs a `range`"));
            }
            let at = (at.as_ref())
                .map(|a| {
                    (a.to_vec().iter())
                        .map(|t| resolve(p, t, playhead))
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
            ops::automation::remove(p, track, *param, at.as_deref())?;
            Value::Null
        }
        Request::AutomationTrim {
            track,
            param,
            range,
            by,
            travel,
        } => {
            let span = marked_span(p, playhead, range.as_ref())?;
            let lift = ops::automation::Lift::of(*by, *travel)?
                .ok_or_else(|| Error::usage("automation.trim needs `by` or `travel`"))?;
            ops::automation::trim(p, track, *param, span, lift)?;
            Value::Null
        }
        Request::AutomationNudge {
            track,
            param,
            range,
            by,
        } => {
            let span = ctx(p, playhead).range(range)?;
            let (from, to) = ops::automation::nudge(p, track, *param, span, *by)?;
            json!({ "from": from, "to": to })
        }
        Request::AutomationDraw {
            track,
            param,
            points,
        } => {
            ops::automation::draw(p, track, *param, points)?;
            Value::Null
        }
        Request::AutomationCut {
            track,
            param,
            at,
            range,
        } => {
            let pick = automation_pick(p, playhead, at.as_ref(), range.as_ref())?;
            let copied = ops::automation::cut(p, track, *param, &pick)?;
            json!({ "track": track, "automation": copied })
        }
        Request::AutomationPaste {
            track,
            at,
            param,
            automation,
        } => {
            let copied = automation.as_ref().ok_or_else(|| {
                Error::usage("automation.paste needs `automation` (the GUI pastes its clipboard)")
            })?;
            let at = speed_at(p, at.as_ref(), playhead, "automation.paste")?;
            let param = param.unwrap_or(copied.param);
            let (from, to) = ops::automation::paste(p, track, at, copied, param)?;
            json!({ "from": from, "to": to })
        }
        Request::AutomationRecord { stop, moves } => {
            let stop = match stop {
                Some(t) => resolve(p, t, playhead)?,
                None => playhead
                    .ok_or_else(|| Error::usage("automation.record needs `stop` (no playhead)"))?,
            };
            ops::recording::record(p, moves, stop, env.automation_glide_ms())?
        }
        Request::AutomationClear { track, mode, at } => {
            let how = match mode {
                AutomationClear::Reset => ops::automation::Clear::Reset,
                AutomationClear::Hold => ops::automation::Clear::Hold(speed_at(
                    p,
                    at.as_ref(),
                    playhead,
                    "automation.clear",
                )?),
            };
            ops::automation::clear(p, track, how)?;
            Value::Null
        }
        Request::VcaAssign { strip, vca } => {
            ops::vcas::assign(p, strip, vca.as_deref())?;
            Value::Null
        }
        Request::VcaSet {
            vca,
            volume_db,
            muted,
            solo,
        } => {
            let props = ops::vcas::VcaProps {
                volume_db: *volume_db,
                muted: *muted,
                solo: *solo,
            };
            ops::vcas::set(p, vca, &props)?;
            Value::Null
        }
        Request::TrackAdd { kind, count } => {
            let most = match kind {
                NewTrack::Video => Some(ops::VIDEO_TRACKS),
                NewTrack::Audio => Some(ops::AUDIO_TRACKS),
                NewTrack::Subtitle => None,
            };
            match most {
                Some(most) if *count > most => {
                    return Err(Error::usage(format!("count must be 0..{most}")));
                }
                None if *count == 0 => {
                    return Err(Error::usage("count must be at least 1"));
                }
                _ => {}
            }
            let ids: Vec<String> = (0..*count)
                .map(|_| match kind {
                    NewTrack::Video => ops::add_track(p, TrackKind::Video),
                    NewTrack::Audio => ops::add_track(p, TrackKind::Audio),
                    NewTrack::Subtitle => ops::subtitles::add_track(p, None),
                })
                .collect();
            json!({ "tracks": ids })
        }
        Request::TrackRemove { track, force } if track.starts_with('S') => {
            ops::subtitles::remove_track(p, track, *force)?;
            Value::Null
        }
        Request::TrackRemove { track, force } => {
            ops::remove_track(p, track, *force)?;
            Value::Null
        }
        Request::TrackMove { track, to } => {
            ops::move_track(p, track, to)?;
            Value::Null
        }
        Request::MarkersRemove { marker } => {
            ops::remove_marker(p, marker)?;
            Value::Null
        }
        Request::SubtitlesAdd {
            text,
            at,
            end,
            duration,
            track,
            place,
            words,
            speaker,
            color,
        } => {
            let start = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            let end = end.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            let duration = duration.as_ref().map(|d| length(p, d)).transpose()?;
            let ti = ops::subtitles::target(p, track.as_deref())?;
            if let Some(w) = words {
                let text = crate::subtitles::normalize(text);
                let frames = match (end, duration) {
                    (Some(e), _) => e - start,
                    (None, Some(d)) => d,
                    (None, None) => i64::MAX,
                };
                ops::subtitles::checked_words(&text, frames, w)?;
            }
            let id = ops::subtitles::add_cue(
                p,
                ti,
                start,
                end,
                duration,
                text,
                *place,
                words.clone().unwrap_or_default(),
            )?;
            ops::subtitles::set_who(p, &id, speaker.as_deref(), color.as_deref())?;
            json!({ "cue": id, "track": p.subtitles[ti].id })
        }
        Request::TitlesAdd {
            text,
            kind,
            align,
            anchor,
            style,
            position,
            zoom,
            rotation,
            opacity,
            look,
            at,
            duration,
            track,
            gap,
        } => {
            let start = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            let frames = match duration {
                Some(d) => length(p, d)?,
                None => ops::titles::default_length(p),
            };
            let look = look
                .as_deref()
                .map(|l| crate::looks::title_look(env, l))
                .transpose()?;
            let base = match &look {
                Some(l) => l.on(text),
                None => Title::new(text.clone()),
            };
            let faded = opacity.or_else(|| look.and_then(|l| l.opacity));
            let title = ops::titles::changed(
                &base,
                &ops::titles::TitleChange {
                    text: None,
                    kind: *kind,
                    align: *align,
                    anchor: *anchor,
                    style: style.clone(),
                    position: position.map(Some),
                    zoom: zoom
                        .as_ref()
                        .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                        .transpose()?,
                    zoom_link: None,
                    rotation: *rotation,
                    look: None,
                    line: None,
                },
            );
            let (id, track) =
                ops::titles::add(p, track.as_deref(), start, frames, &title, faded, *gap)?;
            json!({ "clip": id, "track": track })
        }
        Request::TitlesSet { clip, at, change } => {
            let id = resolve_clip(p, clip, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let change = ops::titles::TitleChange {
                text: change.text.clone(),
                kind: change.kind,
                align: change.align,
                anchor: change.anchor,
                style: change.style.clone(),
                position: change
                    .position
                    .as_deref()
                    .map(ops::titles::position)
                    .transpose()?,
                zoom: change
                    .zoom
                    .as_ref()
                    .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                    .transpose()?,
                zoom_link: change.zoom_link,
                rotation: change.rotation,
                look: change
                    .look
                    .as_deref()
                    .map(|l| crate::looks::title_look(env, l))
                    .transpose()?,
                line: change.line,
            };
            ops::titles::set(p, &id, &change, at)?;
            Value::Null
        }
        Request::GeneratorsAdd {
            kind,
            settings,
            at,
            duration,
            track,
            gap,
        } => {
            let start = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            let frames = match duration {
                Some(d) => length(p, d)?,
                None => ops::titles::default_length(p),
            };
            let made = ops::generators::made(*kind, settings)?;
            let (id, track) = ops::generators::add(p, track.as_deref(), start, frames, made, *gap)?;
            json!({ "clip": id, "track": track })
        }
        Request::GeneratorsSet { clip, settings, at } => {
            let id = resolve_clip(p, clip, playhead)?;
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            ops::generators::set(p, &id, settings, at)?;
            Value::Null
        }
        Request::AdjustmentAdd {
            at,
            duration,
            track,
            gap,
        } => {
            let start = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            let frames = match duration {
                Some(d) => length(p, d)?,
                None => ops::titles::default_length(p),
            };
            let (id, track) =
                ops::titles::add_adjustment(p, track.as_deref(), start, frames, *gap)?;
            json!({ "clip": id, "track": track })
        }
        Request::PictureSet { clips, at, change } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let follow = resolve_follow_opt(p, &change.follow, playhead)?;
            let change = ops::picture::PictureChange {
                dynamic_zoom: change.dynamic_zoom,
                stabilization: change.stabilization,
                position: change
                    .position
                    .as_deref()
                    .map(|at| ops::picture::point("position", at))
                    .transpose()?,
                zoom: change
                    .zoom
                    .as_ref()
                    .map(|z| ops::picture::zoom(&z.to_vec(), "picture"))
                    .transpose()?,
                zoom_link: change.zoom_link,
                rotation: change.rotation,
                anchor: change
                    .anchor
                    .as_deref()
                    .map(|at| ops::picture::point("anchor", at))
                    .transpose()?,
                pitch: change.pitch,
                yaw: change.yaw,
                flip_horizontal: change.flip_horizontal,
                flip_vertical: change.flip_vertical,
                transform_off: change.transform_off,
                crop: [
                    change.crop_left,
                    change.crop_right,
                    change.crop_top,
                    change.crop_bottom,
                ],
                crop_off: change.crop_off,
                crop_softness: change.crop_softness,
                distortion: change.distortion,
                lens_correction_off: change.lens_correction_off,
                composite_mode: change.composite_mode,
                opacity: change.opacity,
                scaling: change.scaling,
                resize_filter: change.resize_filter,
                follow,
            };
            ops::picture::set(p, &ids, &change, at)?;
            Value::Null
        }
        Request::PictureClear { clips, tool } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::picture::clear(p, &ids, *tool)?;
            Value::Null
        }
        Request::PictureStabilize { .. } => {
            let s = stabilize_plan(p, request, playhead)?;
            let shake = env.shake(&s.media, &s.plan, s.look)?;
            let made = crate::stabilize::steadied(&shake, &s.stabilization.values, s.shot);
            ops::picture::stabilized(p, &s.id, s.stabilization, made)?
        }
        Request::PictureReframe { .. } => {
            let mut done = Vec::new();
            for r in reframe_plans(p, request, playhead)? {
                let moved = reframe_move(env, &r)?;
                done.push(ops::picture::reframed(p, &r.id, moved)?);
            }
            json!({ "clips": done })
        }
        Request::PictureAnalyzeLens { .. } => {
            let mut done = Vec::new();
            for plan in lens_plans(p, request, playhead)? {
                let d = env.lens_distortion(&plan.media, &plan.plan, plan.frame)?;
                done.push(ops::picture::lens_analyzed(p, &plan.id, d, plan.at)?);
            }
            json!({ "clips": done })
        }
        Request::RawSet { clips, raw } => {
            let ids = raw_targets(p, clips.as_ref(), playhead)?;
            for id in &ids {
                raw_set_clip(p, id, raw)?;
            }
            Value::Null
        }
        Request::RawReset { clips } => {
            let ids = raw_targets(p, clips.as_ref(), playhead)?;
            for id in &ids {
                raw_reset_clip(p, id)?;
            }
            Value::Null
        }
        Request::RawSidecar { clip, action } => {
            let id = raw_target(p, clip.as_ref(), playhead)?;
            raw_sidecar(p, &id, *action, env, dry_run)?
        }
        Request::GradeSet {
            target,
            node,
            at,
            node_change,
            change,
        } => {
            let of = targets_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            ops::grade::set(p, &of, node.unwrap_or(1), (change, node_change), at)?;
            Value::Null
        }
        Request::GradeClear {
            target,
            node,
            keep_nodes,
            all_layers,
            palette,
            auto_color,
            at,
        } => {
            if *palette == Some(crate::request::GradePalette::Tracker) {
                return Err(Error::usage(
                    "the `tracker` palette has no values to clear: grade.window.track.clear takes off a track",
                ));
            }
            let extra = target.timeline
                || target.layer.is_some()
                || target.group.is_some()
                || *keep_nodes
                || *all_layers
                || *auto_color;
            if *palette == Some(crate::request::GradePalette::Sizing) {
                if extra || node.is_some() {
                    return Err(Error::usage(
                        "the `sizing` palette takes only `clips` and `at`",
                    ));
                }
                let of = grades_of(p, &target.clips, (false, None, None), playhead)?;
                let at = time_or_playhead(p, at.as_ref(), playhead)?;
                for one in &of {
                    if let ops::grade::GradeOf::Clip(id, _) = one {
                        ops::input_sizing::reset(p, id, at)?;
                    }
                }
                return Ok(Value::Null);
            }
            if *palette == Some(crate::request::GradePalette::CameraRaw) {
                if extra || node.is_some() {
                    return Err(Error::usage("the `camera_raw` palette takes only `clips`"));
                }
                let ids = raw_targets(p, target.clips.as_ref(), playhead)?;
                for id in &ids {
                    raw_reset_clip(p, id)?;
                }
                return Ok(Value::Null);
            }
            if *all_layers {
                let others = target.timeline || node.is_some() || *keep_nodes || *auto_color;
                if others || target.layer.is_some() || target.group.is_some() {
                    return Err(Error::usage(
                        "`all_layers` goes alone: not with `timeline`, `group`, `node`, `keep_nodes`, `layer` or `auto_color`",
                    ));
                }
                let of = grades_of(p, &target.clips, (false, None, None), playhead)?;
                ops::grade::clear_layers(p, &of)?;
                return Ok(Value::Null);
            }
            let of = targets_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            match auto_color {
                true => ops::grade::auto_color_removed(p, &of, (*node, *palette), at)?,
                false => ops::grade::clear(p, &of, (*node, *keep_nodes, *palette), at)?,
            }
            Value::Null
        }
        Request::GradePrinter {
            target,
            node,
            at,
            color,
            points,
        } => {
            let of = targets_of(p, target, playhead)?;
            let lights = env.printer_lights();
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let n = (node.unwrap_or(1), at);
            ops::grade::printer(p, &of, n, (*color, *points), &lights)?;
            Value::Null
        }
        Request::GradeAutoColor {
            target,
            node,
            at,
            tool,
        } => {
            let of = target_of(p, target, playhead)?;
            let n = node.unwrap_or(1);
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let legacy = !*tool && env.printer_lights().use_legacy_auto_color;
            let plan = auto_color_plan(p, &of, (n, legacy), at)?;
            ops::grade::auto_color(p, &of, (n, at), env.auto_balance(&plan, legacy)?)?;
            Value::Null
        }
        Request::GradeQualifierPick {
            target,
            node,
            at,
            place,
            places,
            op,
        } => {
            let mut pts = Vec::new();
            if let Some(p0) = place {
                pts.push(*p0);
            }
            pts.extend_from_slice(places);
            if pts.is_empty() {
                return Err(Error::usage("give `place` or `places`"));
            }
            if !pts
                .iter()
                .all(|pt| pt.iter().all(|v| (0.0..=1.0).contains(v)))
            {
                return Err(Error::usage("`place` is from 0 to 1 across and down"));
            }
            let of = target_of(p, target, playhead)?;
            let n = node.unwrap_or(1);
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let plan = pick_plan(p, &of, n, at)?;
            let colors = env.picked_colors(&plan, &pts)?;
            ops::grade::qualifier_pick(p, &of, (n, at), *op, pts, &colors)?;
            Value::Null
        }
        Request::GradeAdd {
            target,
            add,
            node,
            place,
            window,
            matte,
        } => {
            let of = target_of(p, target, playhead)?;
            let matte = (matte.as_deref())
                .map(|m| ops::grade_mattes::node_of(p, &of, m))
                .transpose()?;
            ops::grade::add(p, &of, *add, (*node, *place), (*window, matte))?
        }
        Request::GalleryGrab {
            at,
            album,
            memory,
            grade,
        } => {
            use ops::gallery::Holder;
            let t = time_or_playhead(p, at.as_ref(), playhead)?.ok_or_else(|| {
                Error::usage("gallery.grab needs `at` (--at): there is no playhead")
            })?;
            need_timeline(p)?;
            ops::gallery::open_timeline(p)?;
            let (to, to_pg) = match (album, memory) {
                (Some(_), Some(_)) => {
                    return Err(Error::usage("give `album` or `memory`, not both"));
                }
                (_, Some(m)) => (Holder::Memory(ops::gallery::memory_slot(*m)?), false),
                (a, None) => {
                    let (id, is_pg) = ops::gallery::album_of(p, pg, a.as_deref())?;
                    (Holder::Album(id), is_pg)
                }
            };
            let clip = ops::gallery::graded_clip(p, t)?;
            if grade.group().is_some() {
                ops::color_groups::of_clip(p, &clip)?;
            }
            let plan = still_plan(p, t)?;
            let picture = env.still(&plan, dry_run)?;
            if to_pg && !dry_run {
                env.copy_still(&env.stills_dir(), &env.powergrades_dir(), &picture)?;
            }
            ops::gallery::grab(p, pg, (&clip, t, *grade), (to, picture))?
        }
        Request::GalleryLabel { still, label } => {
            ops::gallery::label(p, pg, still, label)?;
            Value::Null
        }
        Request::GalleryMemoryCopy { still, memory } => {
            if let Some(pic) = ops::gallery::copy_to_memory(p, pg, still, *memory)?
                && !dry_run
            {
                env.copy_still(&env.powergrades_dir(), &env.stills_dir(), &pic)?;
            }
            Value::Null
        }
        Request::GalleryMemoryToStill { memory, album } => {
            let (out, copy_pic) = ops::gallery::copy_from_memory(p, pg, *memory, album.as_deref())?;
            if let Some(pic) = copy_pic
                && !dry_run
            {
                env.copy_still(&env.stills_dir(), &env.powergrades_dir(), &pic)?;
            }
            out
        }
        Request::GalleryMemoryClear { memory } => {
            ops::gallery::clear_memory(p, *memory)?;
            Value::Null
        }
        Request::GalleryMemoryLoad {
            memory,
            clips,
            layer,
            grade,
        } => {
            let timeline = matches!(grade, crate::request::GradeLevel::Timeline);
            let layer = layer_of(timeline, *layer)?;
            let ids = gallery_targets(p, clips.as_ref(), *grade, (None, playhead))?;
            ops::gallery::load_memory(p, *memory, (*grade, layer), &ids)?;
            Value::Null
        }
        Request::GalleryMemoryApply {
            memory,
            clips,
            grade,
            layer,
            keyframes,
            at,
        } => {
            let (keys, at) = gallery_keys(p, *keyframes, at.as_ref(), playhead)?;
            let ids = gallery_targets(p, clips.as_ref(), *grade, (at, playhead))?;
            ops::gallery::apply_memory(p, *memory, (*grade, &ids, *layer), (keys, at))?;
            Value::Null
        }
        Request::GalleryRemove { stills } => {
            ops::gallery::remove(p, pg, &stills.to_vec())?;
            Value::Null
        }
        Request::GalleryMove { stills, album } => {
            let (copied, moved) = ops::gallery::move_stills(p, pg, &stills.to_vec(), album)?;
            if !dry_run {
                let (sd, pd) = (env.stills_dir(), env.powergrades_dir());
                for (to_pg, pic) in copied {
                    match to_pg {
                        true => env.copy_still(&sd, &pd, &pic)?,
                        false => env.copy_still(&pd, &sd, &pic)?,
                    }
                }
            }
            json!({ "moved": moved })
        }
        Request::GalleryAlbumAdd { name, kind } => {
            json!({ "album": ops::gallery::add_album(p, pg, *kind, name.as_deref())? })
        }
        Request::GalleryAlbumRename { album, name } => {
            ops::gallery::rename_album(p, pg, album, name)?;
            Value::Null
        }
        Request::ColorGroupAdd { clips, name } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            json!({ "group": ops::color_groups::add(p, &ids, name.as_deref())? })
        }
        Request::ColorGroupAssign { group, clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::color_groups::assign(p, group, &ids)?;
            Value::Null
        }
        Request::ColorGroupUnassign { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::color_groups::unassign(p, &ids)?;
            Value::Null
        }
        Request::ColorGroupRename { group, name } => {
            ops::color_groups::rename(p, group, name)?;
            Value::Null
        }
        Request::ColorGroupRemove { group } => {
            ops::color_groups::remove(p, group)?;
            Value::Null
        }
        Request::ColorGroupCollapse { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::color_groups::collapse(p, &ids)?;
            Value::Null
        }
        Request::ColorGroupVersionAdd { group, name } => {
            ops::group_versions::add(p, group, name.as_deref())?;
            Value::Null
        }
        Request::ColorGroupVersionLoad { group, version } => {
            ops::group_versions::load(p, group, *version)?;
            Value::Null
        }
        Request::ColorGroupVersionRename {
            group,
            version,
            name,
        } => {
            ops::group_versions::rename(p, group, *version, name)?;
            Value::Null
        }
        Request::ColorGroupVersionRemove { group, version } => {
            ops::group_versions::remove(p, group, *version)?;
            Value::Null
        }
        Request::ColorGroupVersionNext { group } => {
            ops::group_versions::step(p, group, true)?;
            Value::Null
        }
        Request::ColorGroupVersionPrevious { group } => {
            ops::group_versions::step(p, group, false)?;
            Value::Null
        }
        Request::GradeVersionAdd {
            clips,
            name,
            kind,
            first_mark_only,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::add(p, &ids, name.as_deref(), *kind, *first_mark_only)?;
            Value::Null
        }
        Request::GradeVersionNext { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::step(p, &ids, true)?;
            Value::Null
        }
        Request::GradeVersionPrevious { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::step(p, &ids, false)?;
            Value::Null
        }
        Request::GradeVersionLoad {
            clips,
            version,
            kind,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::load(p, &ids, *version, *kind)?;
            Value::Null
        }
        Request::GradeVersionRename {
            clips,
            version,
            name,
            kind,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::rename(p, &ids, *version, name, *kind)?;
            Value::Null
        }
        Request::GradeVersionRemove {
            clips,
            version,
            kind,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::remove(p, &ids, *version, *kind)?;
            Value::Null
        }
        Request::GradeVersionSet {
            clips,
            version,
            kind,
            render_disabled,
            flat_pass,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let flags = (*render_disabled, *flat_pass);
            ops::grade_versions::flag(p, &ids, (*version, *kind), flags)?;
            Value::Null
        }
        Request::GradeVersionRemoveUnused { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::remove_unused(p, &ids)?;
            Value::Null
        }
        Request::GradeVersionToLocal { clips, version } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::grade_versions::to_local(p, &ids, *version)?;
            Value::Null
        }
        Request::GradeVersionUse { kind } => {
            ops::grade_versions::use_kind(p, *kind)?;
            Value::Null
        }
        Request::GradeVersionCopy { to } => {
            ops::grade_versions::copy_all(p, *to)?;
            Value::Null
        }
        Request::GalleryAlbumRemove { album } => {
            ops::gallery::remove_album(p, pg, album)?;
            Value::Null
        }
        Request::GalleryApply {
            still,
            clips,
            grade,
            layer,
            keyframes,
            at,
        } => {
            let (keys, at) = gallery_keys(p, *keyframes, at.as_ref(), playhead)?;
            let ids = gallery_targets(p, clips.as_ref(), *grade, (at, playhead))?;
            ops::gallery::apply(p, pg, still, (*grade, &ids, *layer), (keys, at))?;
            Value::Null
        }
        Request::GalleryAppend {
            still,
            clips,
            layer,
            grade,
            to_node,
            to_input,
            compound,
        } => {
            use ops::grade::GradeOf;
            if to_input.is_some() && to_node.is_none() {
                return Err(Error::usage("`to_input` requires `to_node`"));
            }
            let timeline = matches!(grade, crate::request::GradeLevel::Timeline);
            let side = grade.group();
            let layer = layer_of(timeline, *layer)?;
            let ids = match (clips, timeline) {
                (Some(_), true) => {
                    return Err(Error::usage(
                        "the timeline grade goes to the open timeline: leave out `clips`",
                    ));
                }
                (None, true) => Vec::new(),
                (Some(refs), false) => resolve_clips(p, &refs.to_vec(), playhead)?,
                (None, false) => {
                    let t = playhead
                        .ok_or_else(|| Error::usage("give `clips`: there is no playhead"))?;
                    vec![ops::gallery::graded_clip(p, t)?]
                }
            };
            let to = match side {
                _ if timeline => vec![GradeOf::Timeline],
                Some(_) if layer > 1 => {
                    return Err(Error::usage(
                        "a group grade has no node stack layers: leave out `layer`",
                    ));
                }
                Some(side) => ops::color_groups::grades_of(p, &ids, side)?,
                None => ids.into_iter().map(|id| GradeOf::Clip(id, layer)).collect(),
            };
            let target = to_node.map(|n| (n, to_input.unwrap_or(0)));
            ops::gallery::append(p, pg, still, &to, target, *compound)?;
            Value::Null
        }
        Request::GradeRemove {
            target,
            node,
            extract,
        } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::remove(p, &of, *node, *extract)?;
            Value::Null
        }
        Request::GradeConnect {
            target,
            node,
            input,
            from,
            key,
            output,
        } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::connect(p, &of, (*node, *input), (*from, *key, *output))?;
            Value::Null
        }
        Request::GradeInputRemove { target, node } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::remove_input(p, &of, *node)?;
            Value::Null
        }
        Request::GradeAlphaAdd { target } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::alpha_output(p, &of, true)?;
            Value::Null
        }
        Request::GradeAlphaRemove { target } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::alpha_output(p, &of, false)?;
            Value::Null
        }
        Request::GradePaste {
            target,
            node,
            settings,
        } => {
            let of = targets_of(p, target, playhead)?;
            let settings = settings
                .as_ref()
                .ok_or_else(|| Error::usage("give `settings`: the clipboard has no node"))?;
            ops::grade::paste(p, &of, *node, settings)?;
            Value::Null
        }
        Request::GradeShare { target, node } => {
            let of = target_of(p, target, playhead)?;
            json!({ "shared": ops::shared::share(p, &of, *node)? })
        }
        Request::GradeUnshare { target, node } => {
            let of = target_of(p, target, playhead)?;
            ops::shared::unshare(p, &of, *node)?;
            Value::Null
        }
        Request::GradeSharedAdd {
            target,
            node,
            shared,
        } => {
            let of = target_of(p, target, playhead)?;
            json!({ "node": ops::shared::add(p, &of, *node, *shared)? })
        }
        Request::GradeSharedDelete { shared } => {
            ops::shared::remove(p, *shared)?;
            Value::Null
        }
        Request::GradeRipple {
            clip,
            layer,
            node,
            before,
            clips,
            group,
        } => {
            use ops::grade::GradeOf;
            let layer = layer.unwrap_or(1);
            let from_id = resolve_clip(p, clip, playhead)?;
            let ids = match (*group, clips) {
                (true, Some(_)) => return Err(Error::usage("give `clips` or `group`, not both")),
                (false, None) => return Err(Error::usage("give `clips` or set `group`")),
                (true, None) => ops::color_groups::peers(p, &from_id)?,
                (false, Some(refs)) => resolve_clips(p, &refs.to_vec(), playhead)?,
            };
            let from = GradeOf::Clip(from_id, layer);
            let to: Vec<GradeOf> = ids.into_iter().map(|id| GradeOf::Clip(id, layer)).collect();
            json!({ "clips": ops::ripple::ripple(p, &from, *node, before, &to)? })
        }
        Request::GradeAppendNode {
            clip,
            layer,
            node,
            clips,
        } => {
            use ops::grade::GradeOf;
            let layer = layer.unwrap_or(1);
            let from = GradeOf::Clip(resolve_clip(p, clip, playhead)?, layer);
            let to: Vec<GradeOf> = (resolve_clips(p, &clips.to_vec(), playhead)?.into_iter())
                .map(|id| GradeOf::Clip(id, layer))
                .collect();
            ops::grade::append_node(p, &from, *node, &to)?;
            Value::Null
        }
        Request::GradeApply {
            from,
            prior,
            grade,
            clips,
            level,
            exact,
        } => {
            let at = || playhead.ok_or_else(|| Error::usage("give `clips`: there is no playhead"));
            if *exact {
                if from.is_some() || prior.is_some() {
                    return Err(Error::usage(
                        "give `grade` with `exact`, not `from` or `prior`",
                    ));
                }
                let g = grade
                    .as_ref()
                    .ok_or_else(|| Error::usage("give `grade` with `exact`"))?;
                match level {
                    crate::request::GradeLevel::Timeline => {
                        if clips.is_some() {
                            return Err(Error::usage("give `clips` or `timeline`, not both"));
                        }
                        ops::grade::store(p, &ops::grade::GradeOf::Timeline, g)?;
                        return Ok(json!({ "clips": [] }));
                    }
                    l if l.group().is_some() => {
                        let side = l.group().expect("checked");
                        let to = match clips {
                            Some(refs) => resolve_clips(p, &refs.to_vec(), playhead)?,
                            None => vec![ops::gallery::graded_clip(p, at()?)?],
                        };
                        for of in ops::color_groups::grades_of(p, &to, side)? {
                            ops::grade::store(p, &of, g)?;
                        }
                        return Ok(json!({ "clips": to }));
                    }
                    _ => {
                        let to = match clips {
                            Some(refs) => resolve_clips(p, &refs.to_vec(), playhead)?,
                            None => vec![ops::gallery::graded_clip(p, at()?)?],
                        };
                        for clip in &to {
                            ops::grade::put_whole(p, clip, g.clone())?;
                        }
                        return Ok(json!({ "clips": to }));
                    }
                }
            }
            if *level != crate::request::GradeLevel::Clip {
                return Err(Error::usage("`level` requires `exact`"));
            }
            let (given, to) = match (prior, clips) {
                (Some(_), Some(_)) => {
                    return Err(Error::usage("give `prior` or `clips`, not both"));
                }
                (Some(back @ 1..=2), None) => {
                    let (from, to) = ops::clip_filter::prior(p, at()?, *back)?;
                    (Some(ops::grade::copy_whole(p, &from)?), vec![to])
                }
                (Some(_), None) => return Err(Error::usage("give `prior` 1 or 2")),
                (None, Some(refs)) => (None, resolve_clips(p, &refs.to_vec(), playhead)?),
                (None, None) => (None, vec![ops::gallery::graded_clip(p, at()?)?]),
            };
            let grade = match (given, from, grade) {
                (Some(g), None, None) => g,
                (None, Some(r), None) => {
                    let id = resolve_clip(p, r, playhead)?;
                    ops::grade::copy_whole(p, &id)?
                }
                (None, None, Some(g)) => g.clone(),
                (None, None, None) => {
                    return Err(Error::usage(
                        "give `from`, `prior` or `grade`: the clipboard has no grade",
                    ));
                }
                _ => return Err(Error::usage("give one of `from`, `prior` and `grade`")),
            };
            ops::grade::apply(p, &grade, &to)?;
            json!({ "clips": to })
        }
        Request::GradeCleanup { target, area } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::cleanup(p, &of, *area)?;
            Value::Null
        }
        Request::GradeSwap { target, node, with } => {
            let of = target_of(p, target, playhead)?;
            ops::grade::swap(p, &of, *node, *with)?;
            Value::Null
        }
        Request::GradeSizingSet { clip, at, change } => {
            let id = sizing_clip(p, clip, (false, None, None, None), playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let change = ops::input_sizing::SizingChange {
                pan: change.pan,
                tilt: change.tilt,
                zoom: change.zoom,
                rotate: change.rotate,
                width: change.width,
                height: change.height,
                pitch: change.pitch,
                yaw: change.yaw,
                flip_horizontal: change.flip_horizontal,
                flip_vertical: change.flip_vertical,
            };
            ops::input_sizing::set(p, &id, at, &change)?;
            Value::Null
        }
        Request::GradeKeysAdd {
            target,
            node,
            at,
            kind,
            edl,
        } => {
            if target.sizing {
                let id = keys_sizing(p, target, *node, playhead)?;
                if *edl {
                    return Err(Error::usage("`edl` takes no `sizing`"));
                }
                let at = time_or_playhead(p, at.as_ref(), playhead)?
                    .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
                return ops::input_sizing::add_key(p, &id, at, *kind);
            }
            let of = target_of(p, target, playhead)?;
            if *edl && target.window.is_some() {
                return Err(Error::usage("`edl` takes no `window`"));
            }
            if *edl {
                if of != ops::grade::GradeOf::Timeline {
                    return Err(Error::usage(
                        "`edl` marks go on the timeline grade: give `timeline`",
                    ));
                }
                if at.is_some() || *kind != crate::model::GradeKeyKind::default() {
                    return Err(Error::usage("`edl` takes no `at` or `kind`"));
                }
                return ops::grade_keys::add_marks(p, *node);
            }
            let at = time_or_playhead(p, at.as_ref(), playhead)?
                .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
            ops::grade_keys::add(p, &of, (*node, target.window), at, *kind)?
        }
        Request::GradeKeysSet {
            target,
            node,
            frames,
            at,
            kind,
            start,
            end,
        } => {
            let pick = key_pick(p, frames, at, playhead)?;
            let change = ops::grade_keys::KindChange {
                kind: *kind,
                start: *start,
                end: *end,
            };
            match target.sizing {
                true => {
                    let id = keys_sizing(p, target, *node, playhead)?;
                    ops::input_sizing::set_keys(p, &id, &pick, &change)?;
                }
                false => {
                    let of = target_of(p, target, playhead)?;
                    ops::grade_keys::set(p, &of, (*node, target.window), &pick, &change)?;
                }
            }
            Value::Null
        }
        Request::GradeKeysMove {
            target,
            node,
            frames,
            at,
            by,
            to,
        } => {
            let pick = key_pick(p, frames, at, playhead)?;
            let to = to.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            match target.sizing {
                true => {
                    let id = keys_sizing(p, target, *node, playhead)?;
                    ops::input_sizing::shift_keys(p, &id, &pick, (*by, to))?;
                }
                false => {
                    let of = target_of(p, target, playhead)?;
                    ops::grade_keys::shift(p, &of, (*node, target.window), &pick, (*by, to))?;
                }
            }
            Value::Null
        }
        Request::GradeKeysRemove {
            target,
            node,
            frames,
            at,
            edl,
        } => {
            if target.sizing {
                let id = keys_sizing(p, target, *node, playhead)?;
                if *edl {
                    return Err(Error::usage("`edl` takes no `sizing`"));
                }
                let pick = key_pick(p, frames, at, playhead)?;
                ops::input_sizing::remove_keys(p, &id, &pick)?;
                return Ok(Value::Null);
            }
            let of = target_of(p, target, playhead)?;
            if *edl {
                if frames.is_some() || at.is_some() || target.window.is_some() {
                    return Err(Error::usage("`edl` takes no `frames`, `at` or `window`"));
                }
                ops::grade_keys::remove_marks(p, &of, *node)?;
                return Ok(Value::Null);
            }
            let pick = key_pick(p, frames, at, playhead)?;
            ops::grade_keys::remove(p, &of, (*node, target.window), &pick)?;
            Value::Null
        }
        Request::GradeWindowAdd {
            target,
            node,
            shape,
        } => {
            let of = target_of(p, target, playhead)?;
            let window = ops::grade_windows::add(p, &of, *node, *shape)?;
            json!({ "window": window })
        }
        Request::GradeWindowSet {
            target,
            node,
            window,
            at,
            frame_mode,
            change,
        } => {
            let of = target_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let follow = resolve_follow_opt(p, &change.follow, playhead)?;
            let change = ops::grade_windows::WindowChange {
                on: change.on,
                name: change.name.clone(),
                invert: change.invert,
                mask: change.mask,
                size: change.size,
                aspect: change.aspect,
                pan: change.pan,
                tilt: change.tilt,
                rotate: change.rotate,
                opacity: change.opacity,
                soft: change.soft.clone(),
                inside: change.inside,
                outside: change.outside,
                points: change.points.clone(),
                inner: change.inner.clone(),
                outer: change.outer.clone(),
                auto_key: change.auto_key,
                follow,
            };
            match frame_mode {
                true => ops::grade_windows::set_frame(p, &of, (*node, *window), &change, at)?,
                false => ops::grade_windows::set(p, &of, (*node, *window), &change, at)?,
            }
            Value::Null
        }
        Request::GradeWindowRemove {
            target,
            node,
            window,
        } => {
            let of = target_of(p, target, playhead)?;
            ops::grade_windows::remove(p, &of, *node, *window)?;
            Value::Null
        }
        Request::GradeWindowTrackSet {
            target,
            node,
            window,
            track,
        } => {
            let of = target_of(p, target, playhead)?;
            ops::grade_windows::track(p, &of, (*node, *window), Some(track))?;
            Value::Null
        }
        Request::GradeWindowMoveAdd {
            target,
            node,
            window,
            at,
        } => {
            let of = target_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            ops::grade_windows::move_add(p, &of, (*node, *window), at)?;
            Value::Null
        }
        Request::GradeWindowMoveRemove {
            target,
            node,
            window,
            at,
        } => {
            let of = target_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            ops::grade_windows::move_remove(p, &of, (*node, *window), at)?;
            Value::Null
        }
        Request::GradeWindowTrackClear {
            target,
            node,
            window,
            frames,
        } => {
            let of = target_of(p, target, playhead)?;
            match frames {
                Some(f) => ops::grade_windows::track_cut(p, &of, (*node, *window), *f)?,
                None => ops::grade_windows::track(p, &of, (*node, *window), None)?,
            }
            Value::Null
        }
        Request::GradeWindowTrackRun { .. } => match dry_run {
            true => {
                window_run(p, request, playhead)?;
                Value::Null
            }
            false => window_tracked(p, request, env, playhead)?,
        },
        Request::GradeWindowConvert {
            target,
            node,
            window,
        } => {
            let of = target_of(p, target, playhead)?;
            json!({ "window": ops::grade_windows::convert(p, &of, *node, *window)? })
        }
        Request::GradeMaskClick { .. }
        | Request::GradeMaskPaint { .. }
        | Request::GradeMaskSet { .. }
        | Request::GradeMaskClear { .. } => {
            let edit = mask_edit(p, request, playhead)?;
            if !dry_run {
                for need in &edit.needs {
                    mask_made(env, need)?;
                }
            }
            ops::grade_masks::put(p, &edit.of, edit.n, edit.mask)?;
            edit.out
        }
        Request::GradeMaskTrack { .. } => {
            let edit = mask_track(p, request, playhead)?;
            if !dry_run {
                for need in &edit.needs {
                    mask_made(env, need)?;
                }
                if let Some(need) = &edit.need {
                    mask_tracked(env, need)?;
                }
            }
            ops::grade_masks::put(p, &edit.of, edit.n, edit.mask)?;
            edit.out
        }
        Request::GradeMaskRetrack { download } => {
            let mut after = p.clone();
            let (frames, needs) = mask_retrack(&mut after, *download)?;
            if !dry_run {
                for need in &needs {
                    mask_tracked(env, need)?;
                }
            }
            *p = after;
            json!({ "frames": frames })
        }
        Request::GradeWindowPaste {
            target,
            node,
            window,
            append,
            settings,
            at,
        } => {
            let of = target_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            let copied = settings.as_ref().ok_or_else(|| {
                Error::usage("give `settings`, a window from `grade.window.copy`")
            })?;
            let to = ops::grade_windows::paste(p, &of, *node, (*window, *append), copied, at)?;
            json!({ "window": to })
        }
        Request::EffectsAdd { clips, kind } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            ops::effect::add(p, &ids, *kind)?
        }
        Request::EffectsSet {
            clip,
            effect,
            at,
            change,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            let mask = change
                .mask
                .as_ref()
                .map(|o| {
                    o.as_deref()
                        .map(|m| resolve_mask_set(p, m, playhead))
                        .transpose()
                })
                .transpose()?;
            ops::effect::set(p, &id, *effect, change, mask.as_ref(), at)?;
            Value::Null
        }
        Request::EffectsKey {
            clip,
            effect,
            at,
            ease,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let at = resolve(p, at, playhead)?;
            ops::effect::key(p, &id, *effect, at, *ease)?
        }
        Request::EffectsReset { clip, effect } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::effect::reset(p, &id, *effect)?;
            Value::Null
        }
        Request::EffectsRemove { clip, effect } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::effect::remove(p, &id, *effect)?;
            Value::Null
        }
        Request::EffectsMove { clip, effect, to } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::effect::shift(p, &id, *effect, *to)?;
            Value::Null
        }
        Request::PluginsAdd {
            clips,
            plugin,
            format,
            name,
            at,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let catalog = env.audio_plugins();
            let resolved = ops::plugins::resolve(&catalog, plugin, *format, name.as_deref())?;
            ops::plugins::add(p, &ids, &resolved, *at)?
        }
        Request::PluginsSet {
            clip,
            plugin,
            change,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::plugins::set(p, &id, *plugin, change)?;
            Value::Null
        }
        Request::PluginsReset { clip, plugin } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::plugins::reset(p, &id, *plugin)?;
            Value::Null
        }
        Request::PluginsRemove { clip, plugin } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::plugins::remove(p, &id, *plugin)?;
            Value::Null
        }
        Request::PluginsMove { clip, plugin, to } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::plugins::shift(p, &id, *plugin, *to)?;
            Value::Null
        }
        Request::CompAdd { clip, tool, after } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::add(p, &id, *tool, after.as_deref())?
        }
        Request::CompSet {
            clip,
            node,
            frame,
            change,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let frame = comp_frame(p, &id, *frame, playhead);
            ops::comp::set(p, &id, node, change, frame)?;
            Value::Null
        }
        Request::CompConnect {
            clip,
            node,
            input,
            from,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::connect(p, &id, node, *input, from.as_deref())?;
            Value::Null
        }
        Request::CompRename { clip, node, to } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::rename(p, &id, node, to)?
        }
        Request::CompRemove { clip, node } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::remove(p, &id, node)?;
            Value::Null
        }
        Request::CompPaste {
            clip,
            node,
            from,
            after,
            place,
            replace,
            copy,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let to = match (after.as_deref(), place, replace.as_deref()) {
                (Some(a), None, None) => ops::comp::Landing::After(a),
                (None, Some(at), None) => ops::comp::Landing::At(*at),
                (None, None, Some(r)) => ops::comp::Landing::Over(r),
                (None, None, None) => ops::comp::Landing::Apart,
                _ => {
                    return Err(Error::usage(
                        "comp.paste takes one of `after`, `place` and `replace`",
                    ));
                }
            };
            let pasted = match (copy.as_slice(), node) {
                ([_, ..], None) if from.is_none() => copy.clone(),
                ([], Some(name)) => {
                    let source = match from {
                        Some(f) => resolve_clip(p, f, playhead)?,
                        None => id.clone(),
                    };
                    vec![ops::comp::copied(p, &source, name)?]
                }
                _ => {
                    return Err(Error::usage(
                        "comp.paste takes a `node`, with `from` or without, or a `copy`",
                    ));
                }
            };
            ops::comp::paste(p, &id, pasted, to)?
        }
        Request::CompKey {
            clip,
            node,
            element,
            pattern,
            frame,
            value,
            ease,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let frame = comp_frame(p, &id, *frame, playhead)
                .ok_or_else(|| Error::usage("comp.key needs `frame`, or a playhead"))?;
            let part = match (element, pattern) {
                (Some(_), Some(_)) => {
                    return Err(Error::usage(
                        "comp.key takes `element` or `pattern`, not both",
                    ));
                }
                (Some(e), None) => ops::comp::KeyPart::Element(*e),
                (None, Some(k)) => ops::comp::KeyPart::Pattern(*k),
                (None, None) => ops::comp::KeyPart::Node,
            };
            ops::comp::key(p, &id, (node, part), frame, (*value, *ease))?
        }
        Request::CompReset { clip, node } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::reset(p, &id, node)?;
            Value::Null
        }
        Request::CompLoop {
            clip,
            on,
            ping_pong,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::comp::looping(p, &id, *on, *ping_pong)?;
            Value::Null
        }
        Request::MotionAdd {
            clip,
            node,
            name,
            samples,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::motion::add(p, &id, node, name.as_deref(), samples)?
        }
        Request::MotionSet {
            clip,
            node,
            pattern,
            samples,
            clear,
            remove,
            bends,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let change = ops::motion::PathChange {
                samples: samples.as_deref(),
                clear: *clear,
                remove: remove.as_deref(),
                bends: bends.as_deref(),
            };
            ops::motion::set(p, &id, (node, pattern.unwrap_or(1)), change)?;
            Value::Null
        }
        Request::MotionRemove {
            clip,
            node,
            patterns,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let patterns = patterns.as_ref().map(OneOrMany::to_vec);
            ops::motion::remove(p, &id, node, patterns.as_deref())?;
            Value::Null
        }
        Request::MotionFind { node, download, .. } => {
            let f = find_plan(p, request, playhead)?;
            let found = env.subjects(&f.media, f.subject, f.look, *download)?;
            let tracks =
                crate::motion::joined(&found, f.media.origin(), f.rate, f.frames, &f.rules);
            let mut out = ops::motion::found(p, &f.id, (f.subject, node), tracks)?;
            out["subject"] = json!(f.subject);
            out
        }
        Request::MotionTrack {
            clip,
            node,
            pattern,
            frame,
            way,
            length,
            download,
        } => {
            let id = resolve_clip(p, clip, playhead)?;
            let k = pattern.unwrap_or(1);
            let on = (node.as_str(), k, *frame);
            let (media, start, plan, follow) = track_start(p, &id, on, playhead, (*way, *length))?;
            let found = env.tracked(&media, &plan, follow.clone(), *download)?;
            let (samples, score) =
                crate::motion::followed(&found, start.base, &start.own, start.bounds);
            let ends = (start.frames.0 - start.base, start.frames.1 - start.base);
            let stop = |on: bool, reached: bool, edge: bool| match (on, reached, edge) {
                (false, _, _) => "off",
                (true, true, true) => "clip",
                (true, true, false) => "length",
                (true, false, _) => "stopped",
            };
            let stops = (
                stop(
                    way.backward(),
                    found.first <= follow.frames.0,
                    follow.frames.0 <= ends.0,
                ),
                stop(
                    way.forward(),
                    found.end() >= follow.frames.1,
                    follow.frames.1 >= ends.1,
                ),
            );
            let begun = (start.frame, start.select);
            let mut out = ops::motion::tracked(p, &id, (node, k), samples, begun)?;
            out["clip"] = json!(id);
            out["score"] = json!(score);
            out["backward"] = json!(stops.0);
            out["forward"] = json!(stops.1);
            out
        }
        Request::SubtitlesSet {
            cue,
            text,
            start,
            end,
            place,
            words,
            speaker,
            color,
            style,
        } => {
            let id = resolve_cue(p, cue, playhead)?;
            let start = start
                .as_ref()
                .map(|t| resolve(p, t, playhead))
                .transpose()?;
            let end = end.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            let how = ops::subtitles::set_cue(
                p,
                &id,
                text.as_deref(),
                start,
                end,
                *place,
                words.clone(),
            )?;
            if how == ops::subtitles::Words::Spread {
                time_from_kept(p, env, &id)?;
            }
            ops::subtitles::set_who(p, &id, speaker.as_deref(), color.as_deref())?;
            if let Some(style) = style {
                ops::subtitles::set_style(p, &id, style.clone())?;
            }
            Value::Null
        }
        Request::SubtitlesSetWord { cue, word, style } => {
            let id = resolve_cue(p, cue, playhead)?;
            ops::subtitles::set_word_style(p, &id, *word, style.clone())?;
            Value::Null
        }
        Request::SubtitlesMatchSpeaker { cue } => {
            let id = resolve_cue(p, cue, playhead)?;
            json!({ "cues": ops::subtitles::match_speaker(p, &id)? })
        }
        Request::SubtitlesMove {
            cues,
            by,
            to,
            track,
        } => {
            let ids = resolve_cues(p, &cues.to_vec(), playhead)?;
            let by = by.as_ref().map(|d| length(p, d)).transpose()?;
            let to = to.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            ops::subtitles::move_cues(p, &ids, by, to, track.as_deref())?;
            Value::Null
        }
        Request::SubtitlesRemove { cues } => {
            let ids = resolve_cues(p, &cues.to_vec(), playhead)?;
            ops::subtitles::remove_cues(p, &ids)?;
            Value::Null
        }
        Request::SubtitlesSplit { cue, at } => {
            let id = resolve_cue(p, cue, playhead)?;
            let at = match at {
                Some(t) => resolve(p, t, playhead)?,
                None => need(playhead, "at")?,
            };
            json!({ "cue": ops::subtitles::split_cue(p, &id, at)? })
        }
        Request::SubtitlesJoin { cues } => {
            let ids = resolve_cues(p, &cues.to_vec(), playhead)?;
            json!({ "cue": ops::subtitles::join_cues(p, &ids)? })
        }
        Request::SubtitlesImport {
            path,
            media,
            track,
            at,
            timecode,
            time_base,
        } => {
            let path = match (path, media) {
                (Some(path), None) => path.clone(),
                (None, Some(id)) => {
                    let m = p
                        .pooled(id)
                        .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
                    if m.subtitles.is_none() {
                        return Err(Error::invalid(format!("{id} isn't a subtitle file")));
                    }
                    m.path.clone()
                }
                _ => return Err(Error::usage("name the subtitle file: path or media")),
            };
            let bytes = env.read_file(&path)?;
            let (read, format, encoding) = crate::subtitles::parse(&bytes, &path)?;
            let at = at.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            let mut warnings = read.warnings.clone();
            let placed =
                ops::subtitles::import(p, read, track.as_deref(), at, *timecode, *time_base)?;
            if placed.before_start > 0 {
                warnings.push(format!(
                    "{} cue(s) start before the timeline starts, left out",
                    placed.before_start
                ));
            }
            let fps = p.fps().as_f64();
            let mut v = json!({
                "track": placed.track,
                "cues": placed.cues,
                "placed": placed.placed,
                "format": format,
                "encoding": encoding.name(),
                "time_base": placed.time_base,
                "time_base_why": placed.why,
                "moved_by": format!("{:+.3}s", 0.0 - placed.offset as f64 / fps),
                "moved_by_frames": -placed.offset,
                "warnings": warnings,
            });
            if at.is_none()
                && let Some(end) = placed.end
            {
                v["playhead"] = json!(end);
            }
            v
        }
        Request::SubtitlesTranscribe {
            range,
            tracks,
            track,
            look,
            chars,
            lines,
            gap,
            hear,
            speech,
        } => {
            let looked = look
                .as_deref()
                .map(|l| crate::looks::subtitle_look(env, l))
                .transpose()?;
            let chars = &chars
                .or(looked.as_ref().and_then(|l| l.chars))
                .unwrap_or(42);
            let lines = &lines.or(looked.as_ref().and_then(|l| l.lines)).unwrap_or(1);
            let style = looked.map(|l| l.style);
            if !(1..=60).contains(chars) {
                return Err(Error::usage("chars: 1 to 60 characters per line"));
            }
            if !(1..=2).contains(lines) {
                return Err(Error::usage("lines: 1 or 2"));
            }
            if *gap > 10 {
                return Err(Error::usage("gap: 0 to 10 frames"));
            }
            let (a, b) = transcribed_range(p, range.as_ref(), playhead)?;
            let heard = heard_tracks(p, tracks.as_deref())?;
            let asked = speech.to_asked();
            let part = a > 0 || b < p.end();
            let from = match hear {
                None if part => HearFrom::Mix,
                _ => hearing(*hear, &asked)?,
            };
            let (speech, media, people) = match from {
                HearFrom::Media | HearFrom::Transcript => {
                    let mut sp = p.speakers.clone();
                    let (s, media, people) = clip_speech(
                        p,
                        env,
                        (a, b),
                        &heard,
                        &asked,
                        reuse(from),
                        asked.speakers.then_some(&mut sp),
                    )?;
                    if asked.speakers {
                        p.speakers = sp;
                    }
                    (Arc::new(s), json!(media), people)
                }
                HearFrom::Mix => {
                    upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
                    let s = env.transcribe(&sound_plan(p, a, b, &heard)?, &asked)?;
                    let people = match &s.speakers {
                        Some(run) => {
                            let count = transcript::speaker_count(&s.said);
                            let mut names: Vec<String> = (1..=count)
                                .map(|n| crate::speakers::heard_person(run, n))
                                .collect();
                            if !s.signatures.is_empty()
                                && let Ok(lib) = env.known_voices()
                            {
                                let known: Vec<_> = lib
                                    .voices
                                    .iter()
                                    .filter_map(|kv| Some((kv, kv.centroid()?)))
                                    .collect();
                                let signed: Vec<(u32, &crate::voices::Signature)> =
                                    s.signatures.iter().map(|(&n, sig)| (n, sig)).collect();
                                if !known.is_empty() && !signed.is_empty() {
                                    let mut scores = vec![vec![0.0f32; known.len()]; signed.len()];
                                    for (r, (_, sig)) in signed.iter().enumerate() {
                                        for (c, (kv, vec)) in known.iter().enumerate() {
                                            if sig.model == kv.model {
                                                scores[r][c] =
                                                    crate::voices::cosine(&sig.vector, vec);
                                            }
                                        }
                                    }
                                    for (r, c, _) in crate::voices::best_assignment(
                                        &scores,
                                        crate::voices::MATCH_THRESHOLD,
                                    ) {
                                        let spk = signed[r].0 as usize;
                                        let kv = known[c].0;
                                        let person = p
                                            .speakers
                                            .names
                                            .iter()
                                            .find(|(_, n)| n.eq_ignore_ascii_case(&kv.name))
                                            .map(|(k, _)| k.clone())
                                            .unwrap_or_else(|| crate::voices::known_person(&kv.id));
                                        p.speakers
                                            .names
                                            .entry(person.clone())
                                            .or_insert_with(|| kv.name.clone());
                                        if let Some(color) = &kv.color {
                                            p.speakers
                                                .colors
                                                .entry(person.clone())
                                                .or_insert_with(|| color.clone());
                                        }
                                        if let Some(slot) =
                                            spk.checked_sub(1).and_then(|i| names.get_mut(i))
                                        {
                                            *slot = person;
                                        }
                                    }
                                }
                            }
                            names
                        }
                        None => Vec::new(),
                    };
                    (s, Value::Null, people)
                }
            };
            let made = transcript::cues(
                &speech.said,
                p.fps(),
                transcript::Layout {
                    chars: *chars as usize,
                    lines: *lines as usize,
                    gap: i64::from(*gap),
                },
            );
            let mut warnings = speech.warnings.clone();
            let made: Vec<_> = made.into_iter().filter(|m| a + m.start < b).collect();
            let mut ids = Vec::new();
            let mut on = None;
            if made.is_empty() {
                warnings.push("no speech found".into());
            } else {
                let ti = match track {
                    Some(t) => ops::subtitles::target(p, Some(t))?,
                    None if look.is_some() || p.subtitles.is_empty() => {
                        ops::subtitles::add_shown_track(p, None)
                    }
                    None => p.subtitles.len() - 1,
                };
                if let Some(s) = style {
                    ops::subtitles::unlocked(p, ti)?;
                    p.subtitles[ti].style = s;
                }
                if p.subtitles[ti].language.is_none() {
                    p.subtitles[ti].language = speech.language.clone();
                }
                for m in &made {
                    let (start, end) = (a + m.start, (a + m.end).min(b));
                    let id = ops::subtitles::add_cue(
                        p,
                        ti,
                        start,
                        Some(end.max(start + 1)),
                        None,
                        &m.text,
                        None,
                        m.words.clone(),
                    )?;
                    let who = m.speaker.and_then(|n| people.get(n as usize - 1));
                    ops::subtitles::set_who(p, &id, who.map(String::as_str), None)?;
                    ids.push(id);
                }
                on = Some(p.subtitles[ti].id.clone());
            }
            let mut v = json!({
                "track": on,
                "cues": ids,
                "from": a, "to": b,
                "heard": sounding(p, &heard),
                "hear": from,
                "media": media,
                "model": speech.model,
                "device": device_json(&speech),
                "language": speech.language,
                "timing": speech.timing,
                "find": speech.found,
                "pieces": speech.pieces,
                "longest_piece": speech.longest_piece,
                "warnings": warnings,
                "notes": speech.notes,
            });
            if let Some(by) = &speech.speakers_by {
                v["speakers_by"] = json!(by);
            }
            v
        }
        Request::SubtitlesTimeWords {
            track,
            cues,
            range,
            tracks,
            hear,
            language,
            download,
            find,
            sound_db,
        } => {
            let named = match cues {
                Some(c) => {
                    let ids = resolve_cues(p, &c.to_vec(), playhead)?;
                    if ids.is_empty() {
                        return Err(Error::usage("cues: name at least one cue"));
                    }
                    Some(ids)
                }
                None => None,
            };
            let ti = match (track, &named) {
                (Some(id), Some(ids)) => {
                    let ti = p
                        .subtitle_index(id)
                        .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?;
                    if let Some(other) = ids
                        .iter()
                        .find(|cid| p.find_cue(cid).map(|(t, _)| t) != Some(ti))
                    {
                        return Err(Error::invalid(format!("{other} is not on {id}")));
                    }
                    ti
                }
                (Some(id), None) => p
                    .subtitle_index(id)
                    .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?,
                (None, Some(ids)) => {
                    let first = p
                        .find_cue(&ids[0])
                        .ok_or_else(|| Error::not_found(format!("no cue {}", ids[0])))?
                        .0;
                    if ids
                        .iter()
                        .any(|id| p.find_cue(id).map(|(t, _)| t) != Some(first))
                    {
                        return Err(Error::invalid("the cues to time are on different tracks"));
                    }
                    first
                }
                (None, None) => ops::subtitles::shown(p)?,
            };
            ops::subtitles::unlocked(p, ti)?;
            let span = match (range.as_ref(), named.is_some()) {
                (Some(r), _) => Some(transcribed_range(p, Some(r), playhead)?),
                (None, false) => Some(transcribed_range(p, None, playhead)?),
                (None, true) => None,
            };
            let which: Vec<usize> = p.subtitles[ti]
                .cues
                .iter()
                .enumerate()
                .filter(|(_, c)| span.is_none_or(|(a, b)| c.start < b && c.end() > a))
                .filter(|(_, c)| named.as_ref().is_none_or(|n| n.contains(&c.id)))
                .map(|(i, _)| i)
                .collect();
            if which.is_empty() {
                return Err(Error::invalid(format!(
                    "{} has no cues there to time",
                    p.subtitles[ti].id
                )));
            }
            let (a, b) = which.iter().fold((i64::MAX, i64::MIN), |(lo, hi), &i| {
                let c = &p.subtitles[ti].cues[i];
                (lo.min(c.start), hi.max(c.end()))
            });
            let heard = heard_tracks(p, tracks.as_deref())?;
            let asked = parakeet_asked(language.clone(), *download, *find, *sound_db);
            let (speech, media, from) = hear_speech(p, env, (a, b), &heard, &asked, *hear)?;
            let (words, matched, unmatched) = time_words(p, ti, &which, &speech.said, a);
            json!({
                "track": p.subtitles[ti].id,
                "cues": which.len(),
                "words": words,
                "matched": matched,
                "unmatched": unmatched,
                "heard": sounding(p, &heard),
                "hear": from,
                "media": media,
                "model": speech.model,
                "device": device_json(&speech),
                "language": speech.language,
                "warnings": speech.warnings,
            })
        }
        Request::EditRippleDeleteWords {
            words,
            quiet,
            clear_marks,
            lift,
        } => {
            if words.is_empty() {
                return Err(Error::usage("name the words to cut"));
            }
            let mut spans = Vec::with_capacity(words.len());
            for w in words {
                let start = resolve(p, &w.start, playhead)?;
                let end = resolve(p, &w.end, playhead)?;
                spans.push((start, end));
            }
            let spans = match quiet {
                true => quiet_edges(p, env, &spans)?,
                false => spans,
            };
            let removed = ops::cut_ranges(p, &spans, *lift)?;
            if *clear_marks {
                p.marks.mark_in = None;
                p.marks.mark_out = None;
            }
            json!({
                "removed": removed
                    .iter()
                    .map(|(s, e)| json!({"start": s, "end": e}))
                    .collect::<Vec<_>>(),
                "frames": removed.iter().map(|(s, e)| e - s).sum::<i64>(),
            })
        }
        Request::SubtitlesRetime {
            track,
            tracks,
            words,
            hear,
            language,
            max_offset,
            download,
            find,
            sound_db,
        } => retime_subtitles(
            p,
            env,
            &Retime {
                track: track.as_deref(),
                tracks: tracks.as_deref(),
                words: *words,
                hear: *hear,
                language: language.as_ref(),
                max_offset: max_offset.as_ref(),
                download: *download,
                find: *find,
                sound_db: *sound_db,
            },
        )?,
        Request::TimelineImport {
            path,
            otio,
            mode,
            bin,
            name,
            search,
            unpack,
            flatten,
        } => import_timeline(
            p,
            &Import {
                path: path.as_deref(),
                doc: otio.as_ref(),
                mode: *mode,
                bin: bin.as_deref().unwrap_or_default(),
                name: name.as_deref(),
                search,
                unpack: unpack.as_deref(),
                write: !dry_run,
                flatten: *flatten,
                adopt_rate: true,
            },
            env,
        )?,
        Request::EditCompound {
            clips,
            name,
            bin,
            start_tc,
            alone,
        } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let start_tc = match start_tc {
                Some(tc) => p.flat_settings().start_frames(tc)?,
                None => 0,
            };
            let nested = ops::linked::apart(p, *alone, &ids, |p| {
                ops::compound::nest(
                    p,
                    &ids,
                    name.as_deref(),
                    bin.as_deref().unwrap_or(""),
                    start_tc,
                )
            })?;
            json!({ "clips": nested.clips, "warnings": nested.warnings })
        }
        Request::EditCompoundRange {
            range,
            name,
            bin,
            start_tc,
        } => {
            let span = marked_span(p, playhead, range.as_ref())?;
            let bin = bin.as_deref().unwrap_or("");
            let start_tc = match start_tc {
                Some(tc) => p.flat_settings().start_frames(tc)?,
                None => 0,
            };
            let nested = ops::compound::nest_range(p, span, name.as_deref(), bin, start_tc)?;
            json!({ "clips": nested.clips, "warnings": nested.warnings })
        }
        Request::MediaCompound {
            range,
            name,
            bin,
            start_tc,
        } => {
            let span = marked_span(p, playhead, range.as_ref())?;
            let bin = bin.as_deref().unwrap_or("");
            let start_tc = match start_tc {
                Some(tc) => p.flat_settings().start_frames(tc)?,
                None => 0,
            };
            let (id, warnings) =
                ops::compound::pool_range(p, span, name.as_deref(), bin, start_tc)?;
            json!({ "compound": id, "warnings": warnings })
        }
        Request::MediaCompoundRemove { compound } => {
            ops::compound::remove_pooled(p, compound)?;
            json!({ "removed": compound })
        }
        Request::EditDecompose { clips } => {
            let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
            let ids = ops::compound::leads(p, &ids);
            let (mut made, mut warnings, mut played) = (Vec::new(), Vec::new(), Vec::new());
            let mut seen = seeded_compounds(p);
            for id in &ids {
                if let Some(k) = p.clip(id).and_then(|c| p.clip_compound(c)) {
                    played.extend(otio::played_by(p, k));
                }
                made.extend(decompose(
                    p,
                    id,
                    env,
                    (Lookup::default(), false),
                    &mut seen,
                    &mut warnings,
                )?);
            }
            let at = Lookup {
                played: &played,
                ..Lookup::default()
            };
            fill_contents(p, &made, env, at, &mut seen, &mut warnings);
            json!({ "clips": made, "warnings": warnings })
        }
        Request::Apply { commands, .. } => batch(p, pg, commands, env, playhead, dry_run, None)?,
        Request::SpeakersSet {
            person,
            name,
            color,
        } => {
            let person = person.trim();
            if person.is_empty() {
                return Err(Error::usage("name a person from speakers.list"));
            }
            match color.as_deref().map(str::trim) {
                None => {}
                Some("") => {
                    p.speakers.colors.remove(person);
                }
                Some(c) => {
                    let c = ops::subtitles::checked_color(Some(c), "person's")?;
                    p.speakers
                        .colors
                        .insert(person.to_string(), c.unwrap_or_default());
                }
            }
            match name.as_deref().map(str::trim) {
                None => None,
                Some("") => p.speakers.names.remove(person),
                Some(n) => p.speakers.names.insert(person.to_string(), n.to_string()),
            };
            json!({
                "person": person,
                "name": p.speakers.name(person),
                "color": p.speakers.colors.get(person),
            })
        }
        Request::SpeakersJoin { person, into } => {
            let (from, to) = (p.speakers.key_for(person), p.speakers.key_for(into));
            if from.is_empty() || to.is_empty() {
                return Err(Error::usage("person and into: people from speakers.list"));
            }
            if from == to {
                return Err(Error::invalid(format!("{from} is {to} already")));
            }
            let mut voices = Vec::new();
            for m in &p.media {
                for a in &m.info.audio {
                    let Some(chosen) = transcripts::read(env, m, a.index)? else {
                        continue;
                    };
                    let speech = &chosen.speech;
                    let Some(run) = &speech.speakers else {
                        continue;
                    };
                    for n in 1..=transcript::speaker_count(&speech.said) {
                        let voice = crate::speakers::voice(&m.id, a.index, n);
                        let is = p.speakers.links.get(&voice).cloned();
                        if is.unwrap_or_else(|| crate::speakers::heard_person(run, n)) == from {
                            voices.push(voice);
                        }
                    }
                }
            }
            let voiced = voices.len();
            p.speakers.join(&from, &to, voices);
            let mut cues = 0;
            for t in p.subtitles.iter_mut().filter(|t| !t.locked) {
                for c in t
                    .cues
                    .iter_mut()
                    .filter(|c| c.speaker.as_deref() == Some(&from))
                {
                    c.speaker = Some(to.clone());
                    cues += 1;
                }
            }
            json!({ "person": from, "into": to, "cues": cues, "voices": voiced })
        }
        Request::SpeakersLink {
            media,
            stream,
            speaker,
            person,
        } => {
            if p.pooled(media).is_none() {
                return Err(Error::not_found(format!("no media {media}")));
            }
            let voice = crate::speakers::voice(media, *stream, *speaker);
            match person.as_deref().map(str::trim) {
                Some("") => return Err(Error::usage("person: a name from speakers.list")),
                Some(k) => p.speakers.links.insert(voice.clone(), k.to_string()),
                None => p.speakers.links.remove(&voice),
            };
            json!({ "voice": voice, "person": p.speakers.links.get(&voice) })
        }
        Request::SpeakersAssign {
            media,
            stream,
            start,
            end,
            person,
        } => {
            if p.pooled(media).is_none() {
                return Err(Error::not_found(format!("no media {media}")));
            }
            if !(start.is_finite() && end.is_finite() && end > start) {
                return Err(Error::usage("start and end: seconds, end after start"));
            }
            let person = person.as_deref().map(str::trim).unwrap_or_default();
            p.speakers.assign(crate::speakers::Assigned {
                media: media.clone(),
                stream: *stream,
                start: *start,
                end: *end,
                person: person.to_string(),
            });
            json!({ "media": media, "stream": stream, "start": start, "end": end, "person": person })
        }
        Request::SpeakersMatch {
            media,
            threshold,
            known,
            clips,
            replace,
            download,
        } => {
            let threshold = threshold.unwrap_or(crate::voices::MATCH_THRESHOLD);
            if !threshold.is_finite() || !(0.0..=1.0).contains(&threshold) {
                return Err(Error::usage("threshold: a number from 0 to 1"));
            }
            let target = match media {
                Some(list) => {
                    let mut set = std::collections::BTreeSet::new();
                    for id in list.to_vec() {
                        pool_item(p, &id)?;
                        set.insert(id);
                    }
                    Some(set)
                }
                None => None,
            };
            let mut sp = p.speakers.clone();
            let opts = MatchOptions {
                target: target.as_ref(),
                threshold,
                known: *known,
                clips: *clips,
                replace: *replace,
                download: *download,
            };
            let (report, signed) = match_project_voices(p, &mut sp, env, &opts)?;
            p.speakers = sp;
            let cues = relink_cues(p, &report.relinked);
            json!({
                "known": report.known,
                "matched": report.matched,
                "cues": cues,
                "signed": signed,
                "threshold": threshold,
            })
        }
        Request::SpeakersReset {} => {
            let names = p.speakers.names.len();
            let links = p.speakers.links.len();
            let assigned = p.speakers.assigned.len();
            let colors = p.speakers.colors.len();
            p.speakers = Default::default();
            json!({
                "names": names,
                "links": links,
                "assigned": assigned,
                "colors": colors,
            })
        }
        Request::MediaTranscribe {
            media,
            stream,
            speech,
            again,
        } => {
            let mut sp = p.speakers.clone();
            let ask = MediaTranscribeParams {
                media,
                stream: *stream,
                again: *again,
                asked: speech.to_asked(),
            };
            let out = run_media_transcribe(p, Some(&mut sp), env, &ask)?;
            p.speakers = sp;
            out
        }
        queued if queued.in_queue() => ops::render::change(p, queued)?,
        other => {
            return Err(Error::internal(format!(
                "{} is not a mutation",
                other.method()
            )));
        }
    })
}

fn first_video_sets_format(p: &mut Project, info: &MediaInfo) {
    if p.settings.auto_format
        && let Some(v) = info.video.as_ref().filter(|v| !v.still)
    {
        if p.timelines.is_empty() && p.compound_path.is_empty() {
            p.settings.set_fps(v.fps);
            let drop = v.fps.has_drop_frame() && info.timecode.is_some_and(|t| t.drop_frame);
            p.settings
                .set_drop_frame(drop)
                .expect("the rate has drop-frame");
        }
        adopt_size(p, v);
    }
}

struct PoolFiles(HashMap<PathBuf, Vec<usize>>);

impl PoolFiles {
    fn of(p: &Project) -> Self {
        let mut files = Self(HashMap::new());
        for i in 0..p.media.len() {
            files.note(p, i);
        }
        files
    }

    fn find<'p>(
        &self,
        p: &'p Project,
        (path, sequence): (&Path, &Option<ImageSequence>),
        matte: Option<&crate::model::Matte>,
    ) -> Option<&'p Media> {
        self.0
            .get(path)?
            .iter()
            .map(|&i| &p.media[i])
            .filter(|m| &m.sequence == sequence && m.matte.as_ref() == matte)
            .min_by_key(|m| m.removed)
    }

    fn note(&mut self, p: &Project, i: usize) {
        if p.media[i].subclip.is_none() {
            self.0.entry(p.media[i].path.clone()).or_default().push(i);
        }
    }
}

fn add_media(
    p: &mut Project,
    files: &mut PoolFiles,
    (probed, matte): (ProbedMedia, Option<&crate::model::Matte>),
    still: f64,
) -> (String, Vec<String>) {
    let removed: Vec<(String, bool)> = (p.media.iter())
        .filter(|m| m.removed && m.path == probed.path && m.sequence == probed.sequence)
        .filter(|m| m.matte.as_ref() == matte)
        .map(|m| (m.id.clone(), m.subclip.is_some()))
        .collect();
    let mut subclips = Vec::new();
    for (id, subclip) in removed {
        if bring_back(p, &id, &probed) && subclip {
            subclips.push(id);
        }
    }
    if let Some(existing) = files.find(p, (&probed.path, &probed.sequence), matte)
        && !existing.removed
    {
        return (existing.id.clone(), subclips);
    }
    first_video_sets_format(p, &probed.info);
    let still_secs = probed
        .info
        .video
        .as_ref()
        .filter(|v| v.still)
        .map(|_| still);
    let id = p.alloc_media_id();
    let name = match &probed.sequence {
        Some(s) => s.display(),
        None => probed
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| id.clone()),
    };
    p.media.push(Media {
        id: id.clone(),
        path: probed.path,
        name,
        size: probed.size,
        mtime_ns: probed.mtime_ns,
        info: probed.info,
        marks: Default::default(),
        bin: String::new(),
        color_space: Default::default(),
        input_lut: None,
        alpha_mode: Default::default(),
        upscale: Default::default(),
        left_out: Vec::new(),
        words: Vec::new(),
        still_secs,
        sequence: probed.sequence,
        proxy: None,
        color: None,
        flags: Vec::new(),
        camera: probed.tags.camera,
        created: None,
        scene: probed.tags.scene,
        shot: None,
        take: probed.tags.take,
        comment: probed.tags.comment,
        fingerprint: probed.fingerprint,
        subtitles: probed.subtitles,
        subclip: None,
        markers: Vec::new(),
        removed: false,
        matte: matte.cloned(),
        remote_versions: Vec::new(),
    });
    files.note(p, p.media.len() - 1);
    (id, subclips)
}

fn bring_back(p: &mut Project, id: &str, probed: &ProbedMedia) -> bool {
    let mut back = p.clone();
    let Some(m) = back.media.iter_mut().find(|m| m.id == id) else {
        return false;
    };
    m.removed = false;
    m.size = probed.size;
    m.mtime_ns = probed.mtime_ns;
    m.info = probed.info.clone();
    m.fingerprint = probed.fingerprint.clone();
    m.subtitles = probed.subtitles.clone();
    if !validate::violations(&back).is_empty() {
        return false;
    }
    *p = back;
    true
}

fn still_secs(p: &Project, env: &dyn Env) -> Result<f64> {
    let c = TimeContext {
        start_tc: 0,
        ..p.time_context(None)
    };
    let secs = p
        .settings
        .fps
        .frames_to_secs(c.resolve(&env.still_duration())?);
    if !(secs > 0.0 && secs <= crate::model::STILL_LIMIT_SECS) {
        return Err(Error::invalid(
            "the still duration of the preferences is not from a frame to 17 h 40 min",
        ));
    }
    Ok(secs)
}

#[derive(Default)]
struct FolderImport {
    sequence: bool,
    fps: Option<Rational>,
    media: Vec<String>,
    skipped: Vec<Value>,
}

impl FolderImport {
    fn skip(&mut self, path: &Path, why: &str) {
        self.skipped.push(json!({ "path": path, "why": why }));
    }
}

fn add_folder(
    p: &mut Project,
    env: &dyn Env,
    files: &mut PoolFiles,
    folder: &Folder,
    bin: &str,
    out: &mut FolderImport,
) -> Result<()> {
    if let Some(e) = &folder.error {
        out.skip(&folder.path, e);
        return Ok(());
    }
    ops::add_bin(p, bin)?;
    let runs: HashMap<PathBuf, ImageSequence> = match out.sequence {
        true => folder.runs_here().into_iter().collect(),
        false => HashMap::new(),
    };
    let taken: HashSet<PathBuf> = runs
        .iter()
        .flat_map(|(file, s)| {
            (0..s.count)
                .map(|k| s.file(&folder.path, k))
                .filter(move |f| f != file)
        })
        .collect();
    for file in &folder.files {
        if taken.contains(file) {
            continue;
        }
        if !crate::folder::is_media(file) && !crate::subtitles::is_file(file) {
            out.skip(file, crate::folder::NOT_MEDIA);
            continue;
        }
        let probed = match runs.contains_key(file) {
            true => env.probe_sequence(file, out.fps.unwrap_or(p.fps())),
            false => env.probe(file),
        };
        let probed = match probed {
            Ok(probed) => probed,
            Err(_) if crate::folder::extension(file) == "xml" => {
                out.skip(file, crate::folder::NOT_MEDIA);
                continue;
            }
            Err(e) => {
                match runs.get(file) {
                    Some(s) => out.skip(&folder.path.join(s.display()), &e.message),
                    None => out.skip(file, &e.message),
                }
                continue;
            }
        };
        let still = still_secs(p, env)?;
        let (id, subclips) = add_media(p, files, (probed, None), still);
        let added: Vec<String> = std::iter::once(id).chain(subclips).collect();
        ops::move_media(p, &added, bin)?;
        for id in added {
            if !out.media.contains(&id) {
                out.media.push(id);
            }
        }
    }
    for sub in &folder.folders {
        let name = sub.name();
        if name.trim().is_empty() {
            out.skip(&sub.path, "a folder with a blank name can't be a bin");
            continue;
        }
        let inner = format!("{bin}/{}", name.trim());
        add_folder(p, env, files, sub, &inner, out)?;
    }
    Ok(())
}

fn no_media(path: &Path, skipped: &[Value]) -> String {
    let mut text = format!("no media in {} or the folders in it", path.display());
    let shown: Vec<String> = skipped
        .iter()
        .take(3)
        .map(|s| {
            let file = Path::new(s["path"].as_str().unwrap_or_default());
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}: {}", s["why"].as_str().unwrap_or_default())
        })
        .collect();
    if !shown.is_empty() {
        text.push_str(&format!(" (skipped {}", shown.join("; ")));
        if skipped.len() > shown.len() {
            text.push_str(&format!(" and {} more", skipped.len() - shown.len()));
        }
        text.push(')');
    }
    text
}

fn relink(
    p: &mut Project,
    env: &dyn Env,
    media: Option<&OneOrMany<String>>,
    path: Option<&Path>,
    search: &[PathBuf],
    dry_run: bool,
) -> Result<Value> {
    let ids = match media {
        Some(m) => m.to_vec(),
        None => p
            .pool_media()
            .filter(|m| !env.present(m))
            .map(|m| m.id.clone())
            .collect(),
    };
    let targets: Vec<Media> = ids
        .iter()
        .map(|id| {
            p.pooled(id)
                .cloned()
                .ok_or_else(|| Error::not_found(format!("no media {id}")))
        })
        .collect::<Result<_>>()?;
    let probe = |m: &Media, path: &Path| match (&m.sequence, &m.info.video) {
        (Some(_), Some(v)) => env.probe_sequence(path, v.fps),
        _ => env.probe(path),
    };
    let (mut relinked, mut different, mut not_found) = (Vec::new(), Vec::new(), Vec::new());
    match (path, search.is_empty()) {
        (Some(path), true) => {
            let [m] = targets.as_slice() else {
                return Err(Error::usage(
                    "media.relink with a `path` takes one media id",
                ));
            };
            let probed = probe(m, path)?;
            let why = differs(m, &probed);
            relinked.push(json!({
                "media": m.id, "path": probed.path, "same": why.is_none(), "why": why,
            }));
            replace_file(p, env, &m.id, probed, why.is_none(), dry_run)?;
        }
        (None, false) => {
            let name = |m: &Media| m.path.file_name().map(OsStr::to_os_string);
            let names: HashSet<OsString> = targets.iter().filter_map(name).collect();
            let found = env.find_files(search, &names);
            for m in &targets {
                let mut candidates = name(m)
                    .and_then(|n| found.get(&n))
                    .cloned()
                    .unwrap_or_default();
                candidates.sort_by_key(|c| std::cmp::Reverse(common_tail(&m.path, c)));
                let mut first_difference = None;
                let mut matched = None;
                for c in candidates.iter().filter(|c| **c != m.path) {
                    let Ok(probed) = probe(m, c) else { continue };
                    match differs(m, &probed) {
                        None => {
                            matched = Some(probed);
                            break;
                        }
                        Some(why) => {
                            first_difference.get_or_insert((probed.path, why));
                        }
                    }
                }
                match (matched, first_difference) {
                    (Some(probed), _) => {
                        relinked.push(json!({ "media": m.id, "path": probed.path, "same": true }));
                        replace_file(p, env, &m.id, probed, true, dry_run)?;
                    }
                    (None, Some((path, why))) => {
                        different.push(json!({ "media": m.id, "path": path, "why": why }));
                    }
                    (None, None) => not_found.push(json!({ "media": m.id, "name": m.name })),
                }
            }
        }
        _ => {
            return Err(Error::usage(
                "media.relink takes either a `path` for one item or `search` folders",
            ));
        }
    }
    Ok(json!({ "relinked": relinked, "different": different, "not_found": not_found }))
}

fn differs(m: &Media, probed: &ProbedMedia) -> Option<String> {
    let (a, b) = (&m.info, &probed.info);
    match (&m.sequence, &probed.sequence) {
        (Some(s), Some(t)) if s.count != t.count => {
            return Some(format!("{} pictures, not {}", t.count, s.count));
        }
        (Some(_), None) | (None, Some(_)) => {
            return Some("an image sequence and a single file".into());
        }
        _ => {}
    }
    if m.subtitles.is_some() != probed.subtitles.is_some() {
        return Some("a subtitle file and a media file".into());
    }
    if probed.size != m.size {
        return Some(format!("{} bytes, not {}", probed.size, m.size));
    }
    match (&a.video, &b.video) {
        (Some(v), Some(w)) => {
            if (v.codec.as_str(), v.width, v.height) != (w.codec.as_str(), w.width, w.height) {
                return Some(format!(
                    "{} {}×{}, not {} {}×{}",
                    w.codec, w.width, w.height, v.codec, v.width, v.height
                ));
            }
            if v.fps != w.fps {
                return Some(format!("{} fps, not {}", w.fps, v.fps));
            }
        }
        (None, None) => {}
        _ => return Some("one has pictures, the other not".into()),
    }
    let sound = |i: &MediaInfo| -> Vec<(String, u32, u16)> {
        i.audio
            .iter()
            .map(|s| (s.codec.clone(), s.sample_rate, s.channels))
            .collect()
    };
    if sound(a) != sound(b) {
        return Some("other audio streams".into());
    }
    let slack = a.video.as_ref().map_or(0.001, |v| 0.5 / v.fps.as_f64());
    if (a.duration - b.duration).abs() > slack {
        return Some(format!("{:.3} s long, not {:.3}", b.duration, a.duration));
    }
    if a.timecode != b.timecode {
        return Some("another start timecode".into());
    }
    match (&m.fingerprint, &probed.fingerprint) {
        (Some(x), Some(y)) if x != y => Some("other content (fingerprint)".into()),
        _ => None,
    }
}

fn common_tail(a: &Path, b: &Path) -> usize {
    let dirs = |p: &Path| -> Vec<OsString> {
        p.parent()
            .into_iter()
            .flat_map(Path::components)
            .map(|c| c.as_os_str().to_os_string())
            .collect()
    };
    let (a, b) = (dirs(a), dirs(b));
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

fn replace_file(
    p: &mut Project,
    env: &dyn Env,
    id: &str,
    probed: ProbedMedia,
    same: bool,
    dry_run: bool,
) -> Result<()> {
    let old = p
        .media(id)
        .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
    let frames = p.media_frames(old);
    let m = p
        .media
        .iter_mut()
        .find(|m| m.id == id)
        .expect("found above");
    match m.proxy.as_mut() {
        Some(proxy) if same => {
            (proxy.source_size, proxy.source_mtime_ns) = (probed.size, probed.mtime_ns);
        }
        Some(_) => {
            let old = m.proxy.take().expect("a proxy");
            if !dry_run {
                env.remove_proxy_file(&old.path_in(&env.proxy_dir()))?;
            }
        }
        None => {}
    }
    m.path = probed.path;
    m.size = probed.size;
    m.mtime_ns = probed.mtime_ns;
    m.info = probed.info;
    m.sequence = probed.sequence;
    m.fingerprint = probed.fingerprint;
    m.subtitles = probed.subtitles;
    if p.media(id).map(|m| p.media_frames(m)) != Some(frames) {
        forget_tape_marks(p, id);
    }
    Ok(())
}

fn adopt_size(p: &mut Project, v: &VideoInfo) {
    (p.settings.width, p.settings.height) = v.display_size();
    p.settings.auto_format = false;
}

struct Import<'a> {
    path: Option<&'a Path>,
    doc: Option<&'a Value>,
    mode: ImportMode,
    bin: &'a str,
    name: Option<&'a str>,
    search: &'a [PathBuf],
    unpack: Option<&'a Path>,
    write: bool,
    flatten: bool,
    adopt_rate: bool,
}

type MediaIds = HashMap<(String, bool, Option<String>), String>;

fn media_key(c: &otio::ImportedClip) -> (String, bool, Option<String>) {
    (
        c.media.url.clone(),
        c.media.sequence.is_some(),
        c.media_id.clone(),
    )
}

fn find_media<'a>(
    p: &mut Project,
    clips: impl IntoIterator<Item = &'a otio::ImportedClip>,
    env: &dyn Env,
    dirs: &[PathBuf],
    hint: bool,
) -> Result<(MediaIds, Vec<String>)> {
    let mut ids = MediaIds::new();
    let mut media = Vec::new();
    let mut found: HashSet<String> = HashSet::new();
    let mut files = PoolFiles::of(p);
    let mut missing: Vec<&str> = Vec::new();
    for c in clips.into_iter().filter(|c| !c.is_block()) {
        let m = &c.media;
        if ids.contains_key(&media_key(c)) || missing.contains(&m.shown.as_str()) {
            continue;
        }
        let probe = |path: &Path| match m.sequence {
            Some(rate) => env.probe_sequence(path, rate),
            None => env.probe(path),
        };
        let probed = m
            .paths
            .iter()
            .find_map(|path| probe(path).ok())
            .or_else(|| {
                (!m.file_name.is_empty())
                    .then(|| {
                        env.find_file(dirs, std::ffi::OsStr::new(&m.file_name))
                            .iter()
                            .find_map(|path| probe(path).ok())
                    })
                    .flatten()
            });
        match probed {
            Some(probed) => {
                let still = still_secs(p, env)?;
                let (id, _) = add_media(p, &mut files, (probed, None), still);
                if found.insert(id.clone()) {
                    media.push(id.clone());
                }
                ids.insert(media_key(c), id);
            }
            None => missing.push(&m.shown),
        }
    }
    if !missing.is_empty() {
        return Err(Error::media(format!(
            "{} media file(s) not found: {}{}",
            missing.len(),
            missing.join(", "),
            if hint {
                "; pass `search` folders to look for them by name (subfolders too)"
            } else {
                ""
            }
        )));
    }
    Ok((ids, media))
}

fn groups_to_rate(p: &mut Project, from: Rational) {
    let to = p.settings.fps;
    for g in &mut p.groups {
        g.start = rescale(g.start, from, to);
        for c in g.rows.iter_mut().flat_map(|r| &mut r.clips) {
            c.at = rescale(c.at, from, to);
            c.hidden = rescale(c.hidden, from, to);
            c.head = rescale(c.head, from, to);
            c.tail = rescale(c.tail, from, to);
        }
    }
}

fn at_project_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, false);
}

fn frames_kept(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, true);
}

fn kept_frames_note(from: Rational, to: Rational) -> String {
    let speed = crate::model::Speed::percent(to.as_f64() / from.as_f64());
    format!(
        "the {from} fps file keeps its frame numbers in the {to} fps timeline: it plays at {speed}% speed"
    )
}

fn faster(speed: Option<&crate::model::Speed>, ratio: f64) -> (crate::model::Speed, i64, i64) {
    use crate::model::{Section, Speed};
    use crate::render::Pace;
    let old = speed.cloned().unwrap_or_else(|| Speed::constant(1.0));
    let sections: Vec<Section> = (old.sections.iter())
        .map(|s| Section {
            from: s.from * ratio,
            speed: s.speed * ratio,
            ..*s
        })
        .collect();
    let new = Speed {
        sections: sections.into(),
        skip: old.skip,
        effect: None,
    };
    let was = match speed {
        Some(_) => Pace::mapped(old.sections.clone(), old.skip).shown(),
        None => 0,
    };
    let now = Pace::mapped(new.sections.clone(), new.skip).shown();
    (new, was, now)
}

fn on_grid(exact: f64, den: i64) -> (i64, f64) {
    let units = (exact * den as f64).round() as i64;
    (
        units.div_euclid(den),
        units.rem_euclid(den) as f64 / den as f64,
    )
}

fn exact_parts(exact: f64, den: i64) -> (i64, f64) {
    const FINE: i64 = 1_000_000;
    let (whole, rest) = on_grid(exact, den);
    match (whole as f64 + rest - exact).abs() * (FINE as f64) < 1.0 {
        true => (whole, rest),
        false => on_grid(exact, FINE),
    }
}

fn to_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds, keep: bool) {
    let pool: HashMap<&str, &Media> = p.media.iter().map(|m| (m.id.as_str(), m)).collect();
    let (from, to) = (t.fps, p.fps());
    let keep = keep && from != to;
    let conv = |f: i64| match keep {
        true => f,
        false => rescale(f, from, to),
    };
    let ratio = to.as_f64() / from.as_f64();
    let scaled = from != to && !keep;
    let retime = |list: &mut Vec<Value>| {
        if scaled && !list.is_empty() {
            let mut e = Effects {
                from: 0,
                list: std::mem::take(list).into_iter().map(Kept::from).collect(),
            };
            e.retime(|x| (x * ratio).round());
            e.scale_handles(ratio);
            *list = e.list.into_iter().map(Kept::into_value).collect();
        }
    };
    for c in &mut t.clips {
        let m = match c.is_block() {
            true => None,
            false => pool.get(ids[&media_key(c)].as_str()).copied(),
        };
        let tc = match (m, c.counted) {
            (Some(m), otio::Counted::ByTimecode) if m.sequence.is_none() => m.timecode_at(from),
            (Some(m), otio::Counted::ByTimecode | otio::Counted::InFile) => m.skipped_at(from),
            _ => 0.0,
        };
        c.counted = otio::Counted::InItem;
        let (start, end) = (conv(c.start), conv(c.end()));
        let plays = c.compound.is_some() || m.is_some_and(|m| !m.is_still());
        let paced = (keep && plays).then(|| faster(c.speed.as_ref(), ratio));
        let (was, now) = paced.as_ref().map_or((0, 0), |(_, was, now)| (*was, *now));
        let exact = ((c.source_in - was) as f64 + c.source_rest - tc) * ratio;
        let den = m.map_or(1, |m| to.over(m.rate(to)).den());
        (c.source_in, c.source_rest) = match (keep, paced.is_some(), den) {
            (true, false, _) => (c.source_in - tc.round() as i64, 0.0),
            (true, true, den) => {
                let (whole, rest) = exact_parts(exact, den);
                (whole + now, rest)
            }
            (false, _, 1) => (conv(c.source_in - tc.round() as i64), 0.0),
            (false, _, den) => on_grid(exact, den),
        };
        if let Some(ic) = c.compound.as_mut() {
            let shown = match keep {
                true => ((end - start) as f64 * ratio).ceil() as i64,
                false => end - start,
            };
            ic.frames = ic.frames.max(rescale(c.source_in + shown, to, ic.fps));
        }
        if let Some((speed, ..)) = paced {
            c.speed = (speed.scalar() != Some(1.0)).then_some(speed);
        }
        retime(&mut c.effects);
        retime(&mut c.audio_effects);
        if scaled {
            c.gain_keys = crate::keyframes::scaled(&c.gain_keys, conv, ratio);
            c.pan_keys = crate::keyframes::scaled(&c.pan_keys, conv, ratio);
            for k in &mut c.markers {
                k.at = conv(k.at);
                k.duration = conv(k.duration).max(1);
            }
            if let Some(picture) = c.picture.as_mut() {
                picture.scale_times(&conv, &|_| ratio);
            }
            for g in c
                .versions
                .iter_mut()
                .flat_map(crate::model::GradeVersions::grades_mut)
            {
                g.map_key_frames(conv);
            }
            for g in c
                .remote_versions
                .iter_mut()
                .filter_map(|v| v.grade.as_mut())
            {
                g.map_key_frames(conv);
            }
            if let Some(title) = c.title.as_mut().filter(|t| t.is_keyed()) {
                title.each_line(|line| {
                    let mut picture = line.as_picture();
                    picture.scale_times(&conv, &|_| ratio);
                    line.move_handles(conv);
                    line.take_picture(&picture);
                });
                crate::effect_keys::Keyed::scale_key_times(title, &conv, &|_| ratio);
            }
            if let Some(reference) = c.generator.as_mut() {
                otio::generators::scale_keys(reference, conv, ratio);
            }
        }
        for k in &mut c.markers {
            let shifted = k.at - tc.round() as i64;
            k.at = if scaled { conv(shifted) } else { shifted }.max(0);
            if scaled {
                k.duration = conv(k.duration).max(1);
            }
        }
        (c.start, c.duration) = (start, end - start);
    }
    for x in &mut t.transitions {
        (x.before, x.after) = (conv(x.before), conv(x.after));
        if scaled {
            otio::transitions::scale_curve(&mut x.otio, conv, ratio);
        }
    }
    for k in &mut t.markers {
        (k.at, k.duration) = (conv(k.at), conv(k.duration).max(1));
    }
    t.marks = crate::model::Marks {
        mark_in: t.marks.mark_in.map(conv),
        mark_out: t.marks.mark_out.map(conv),
        audio: t.marks.audio.map(|a| crate::model::MarkPair {
            mark_in: a.mark_in.map(conv),
            mark_out: a.mark_out.map(conv),
        }),
    };
    t.fps = to;
}

fn imported_picture(
    c: &otio::ImportedClip,
    takes: bool,
    size: [f64; 2],
    warnings: &mut Vec<String>,
) -> (Vec<Value>, Option<Picture>) {
    let (effects, picture) = match takes && c.has_picture() {
        false => (c.effects.clone(), c.picture.clone()),
        true => otio::picture::take(&c.effects, c.picture.as_ref(), c.key_origin()).unwrap_or_else(
            |names| {
                otio::note_kept(warnings, &names);
                (c.effects.clone(), None)
            },
        ),
    };
    let picture = picture.and_then(|pic| ops::picture::ungraded_usual(pic, size));
    (effects, picture)
}

fn reach(most: i64, ok: impl Fn(i64) -> bool) -> i64 {
    let (mut low, mut high) = (0, most.max(0));
    while low < high {
        let mid = (low + high + 1) / 2;
        if ok(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

fn fit_frames(hi: i64, host_fps: Rational, own_fps: Rational) -> i64 {
    let mut f = rescale(hi, host_fps, own_fps);
    if own_fps != host_fps && rescale(f, own_fps, host_fps) < hi {
        f += 1;
    }
    f
}

fn imported_compound_name(c: &otio::ImportedClip, ic: &otio::ImportedCompound) -> String {
    if !c.name.trim().is_empty() {
        return c.name.clone();
    }
    ic.stack["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Compound Clip")
        .to_string()
}

fn register_imported_compound(
    p: &mut Project,
    c: &otio::ImportedClip,
    ic: &otio::ImportedCompound,
    hi: i64,
    reuse: bool,
    seen: &mut HashMap<String, String>,
) -> String {
    let need = fit_frames(hi, p.fps(), ic.fps);
    let frames = ic.frames.max(need);
    if reuse
        && let Some(id) = ic
            .compound_id
            .as_ref()
            .filter(|id| p.compound(id).is_some())
            .cloned()
    {
        if let Some(k) = p.compound_mut(&id) {
            k.frames = k.frames.max(frames);
        }
        return id;
    }
    let key = &ic.sequence_id;
    if let Some(id) = seen.get(key).cloned() {
        if let Some(k) = p.compound_mut(&id) {
            k.frames = k.frames.max(frames);
        }
        return id;
    }
    let id = p.alloc_compound_id();
    p.compounds.push(Compound {
        id: id.clone(),
        name: imported_compound_name(c, ic),
        bin: String::new(),
        removed: true,
        sequence_id: ic.sequence_id.clone(),
        fps: ic.fps,
        drop_frame: ic.drop_frame,
        start_tc: ic.start_tc,
        frames,
        tracks: SharedVec::new(),
        marks: Marks::default(),
        markers: ic.markers.clone(),
        kept_otio: Some(ic.stack.clone()),
        multicam: ic.angle.is_some(),
        multicam_audio: ic.multicam_audio,
    });
    seen.insert(key.clone(), id.clone());
    id
}

fn seeded_compounds(p: &Project) -> HashMap<String, String> {
    p.compounds
        .iter()
        .filter(|k| k.removed)
        .map(|k| (k.sequence_id.clone(), k.id.clone()))
        .collect()
}

struct PlaceOpts<'a> {
    offset: i64,
    tracks: &'a HashMap<String, String>,
    keep_ids: bool,
    reuse_compounds: bool,
    compounds: &'a mut HashMap<String, String>,
}

fn imported_sound(info: &MediaInfo, c: &otio::ImportedClip) -> (u32, Vec<u32>) {
    let streams = info.audio.len() as u32;
    let fits = |stream: u32, ch: &u32| *ch < u32::from(info.stream_channels(stream));
    if let Some(stream) = c.stream.filter(|&s| s < streams) {
        let channels = c.channels.iter().copied().filter(|ch| fits(stream, ch));
        return (stream, channels.collect());
    }
    let found: Vec<(u32, u32)> = c
        .sources
        .iter()
        .filter_map(|&(track, ch)| info.of_sound_track(track as usize, ch))
        .collect();
    let Some(&(stream, _)) = found.first() else {
        return (0, Vec::new());
    };
    let channels: Vec<u32> = found
        .iter()
        .filter(|&&(s, _)| s == stream)
        .map(|&(_, ch)| ch)
        .collect();
    let all = (0..u32::from(info.stream_channels(stream))).collect::<Vec<_>>();
    match channels == all {
        true => (stream, Vec::new()),
        false => (stream, channels),
    }
}

fn place_imported(
    p: &mut Project,
    t: &otio::Imported,
    ids: &MediaIds,
    opts: PlaceOpts<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let PlaceOpts {
        offset,
        tracks,
        keep_ids,
        reuse_compounds,
        compounds: imported_compounds,
    } = opts;
    let color = |c: &otio::ImportedClip| match (&c.own_color, keep_ids) {
        (Some(own), true) => own.clone(),
        _ => c.color.clone(),
    };
    let mut taken: HashSet<String> = HashSet::new();
    if keep_ids {
        for t in &p.tracks {
            taken.extend(t.clips.iter().map(|c| c.id.clone()));
            taken.extend(t.transitions.iter().map(|x| x.id.clone()));
        }
    }
    let mut clip_id = |p: &mut Project, kept: &Option<String>| match kept
        .as_ref()
        .filter(|id| keep_ids && taken.insert(id.to_string()))
    {
        Some(id) => id.clone(),
        None => p.alloc_clip_id(),
    };
    let mut placed: HashSet<String> = HashSet::new();
    let pool: HashMap<String, usize> = p
        .media
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id.clone(), i))
        .collect();
    debug_assert_eq!(t.fps, p.fps(), "converted first (at_project_rate)");
    let track_of = |id: &str| tracks.get(id).cloned().unwrap_or_else(|| id.to_string());
    let carry = |list: &[Value], first: i64| {
        (!list.is_empty()).then(|| Effects {
            from: first,
            list: list.iter().cloned().map(Kept::from).collect(),
        })
    };

    let mut clips = Vec::new();
    let mut made: HashMap<usize, (String, String)> = HashMap::new();
    let mut links = ops::linked::Relink::new(p);
    for c in &t.clips {
        if c.is_block() {
            let (start, end) = (offset + c.start, offset + c.end());
            if end - start < 1 {
                continue;
            }
            let source_in = c.source_in;
            let title = c
                .title_from
                .as_ref()
                .and_then(|r| otio::titles::from_editor(r, p.height()))
                .zip(c.title.as_ref())
                .map(|(t, read)| otio::titles::with_keys_of(t, read))
                .or_else(|| c.title.clone());
            let takes = c.compound.is_some() || c.has_picture();
            let (effects, picture) = imported_picture(c, takes, p.frame_size(), warnings);
            let id = clip_id(p, &c.id);
            clips.push(id.clone());
            made.insert(c.key, (id.clone(), track_of(&c.track)));
            let clip_markers = ops::build_markers(
                p,
                c.markers
                    .iter()
                    .map(|k| ops::NewMarker {
                        kept: k.id.clone().filter(|_| keep_ids),
                        at: k.at,
                        duration: k.duration,
                        name: k.name.clone(),
                        color: Some(k.color.clone()),
                        note: k.note.clone(),
                        keywords: k.keywords.clone(),
                    })
                    .collect(),
            )?;
            let mut clip = Clip {
                id,
                media: String::new(),
                start,
                duration: end - start,
                source_in,
                phase: 0.0,
                video: c.video,
                audio: None,
                enabled: c.enabled,
                name: (!c.name.is_empty()).then(|| c.name.clone()),
                effects: carry(&effects, source_in),
                generator: c.generator.as_ref().map(|reference| {
                    otio::generators::read(reference, source_in).unwrap_or_else(|| {
                        Generator::Carried {
                            reference: reference.clone().into(),
                        }
                    })
                }),
                title,
                adjustment: c.adjustment,
                picture: picture.map(Into::into),
                compound: None,
                speed: c.speed.clone(),
                retime: c.retime,
                color: color(c),
                render_cache: crate::model::ClipCache::Auto,
                link: c
                    .link
                    .filter(|_| c.compound.is_some() || c.has_no_media())
                    .map(|l| links.of(l)),
                linked_at: None,
                color_group: c.color_group.clone().filter(|_| keep_ids),
                angle: c.compound.as_ref().and_then(|ic| ic.angle),
                versions: c.versions.clone(),
                takes: c.takes.clone().filter(|_| keep_ids),
                camera_raw: None,
                rendered: false,
                grade_modified: None,
                sound_channels: c.sound_channels.clone(),
                markers: clip_markers,
            };
            clip.linked_at = clip.link.and(c.linked_at);
            if !clip.takes_speed() {
                clip.speed = None;
            }
            let hi = clip.shown().1;
            if let Some(ic) = c.compound.as_ref() {
                clip.compound = Some(register_imported_compound(
                    p,
                    c,
                    ic,
                    hi,
                    reuse_compounds,
                    imported_compounds,
                ));
                if clip.name == p.clip_compound(&clip).map(|k| k.name.clone()) {
                    clip.name = None;
                }
            }
            put_imported(p, &track_of(&c.track), c.layer, clip);
            placed.insert(track_of(&c.track));
            continue;
        }
        let m = p.media[pool[&ids[&media_key(c)]]].clone();
        let frames = p.media_limit(&m);
        let label = if c.name.is_empty() { &m.name } else { &c.name };
        let mut start = offset + c.start;
        let end = offset + c.end();
        let mut source_in = c.source_in;
        let keys_from = c.key_origin();
        if c.video && m.info.video.is_none() {
            warnings.push(format!("{label}: {} has no video; left out", m.name));
            continue;
        }
        let still = m.is_still();
        if source_in < 0 && !still {
            warnings.push(format!(
                "{label}: {} frame(s) before the start of {} were left out",
                -source_in, m.name
            ));
            start -= source_in;
            source_in = 0;
        }
        let pace = c.pace();
        let inside = |k: i64| (0..frames).contains(&(source_in + pace.offset(k)));
        let duration = if still {
            (end - start).min(frames)
        } else {
            reach(end - start, |d| d < 1 || inside(d - 1))
        };
        if duration < end - start {
            let side = if pace.speed() < 0.0 {
                "before the start"
            } else {
                "past the end"
            };
            warnings.push(format!(
                "{label}: {} frame(s) {side} of {} were left out",
                end - start - duration.max(0),
                m.name
            ));
        }
        if duration < 1 {
            continue;
        }
        let (stream, channels) = imported_sound(&m.info, c);
        let audio = (c.audio && !m.info.audio.is_empty()).then(|| ClipAudio {
            stream,
            channels: channels.clone(),
            gain_db: c.gain_db.clamp(*GAIN.start(), *GAIN.end()),
            gain_keys: c
                .gain_keys
                .iter()
                .map(|k| crate::model::Keyframe {
                    frame: k.frame + keys_from,
                    ..*k
                })
                .collect(),
            muted: c.muted,
            pan: c.pan.clamp(*PAN.start(), *PAN.end()),
            pan_on: c.pan_on,
            pan_keys: c
                .pan_keys
                .iter()
                .map(|k| crate::model::Keyframe {
                    frame: k.frame + keys_from,
                    ..*k
                })
                .collect(),
            equalizer: c
                .equalizer
                .clone()
                .filter(|e| crate::equalizer::problem(e).is_none()),
            dialogue_leveler: c
                .dialogue_leveler
                .filter(|l| crate::leveler::problem(l).is_none()),
            compressor: c
                .compressor
                .filter(|k| crate::compressor::problem(k).is_none()),
            noise_reduction: c
                .noise_reduction
                .filter(|n| crate::noise_reduction::problem(n).is_none()),
            reverb: c.reverb.filter(|r| crate::reverb::problem(r).is_none()),
            plugins: c
                .audio_plugins
                .iter()
                .filter(|x| crate::plugins::problem(x).is_none())
                .cloned()
                .collect(),
            effects: carry(&c.audio_effects, c.source_in),
            voice_isolation: c
                .voice_isolation
                .filter(|v| ops::ISOLATION.contains(&v.amount)),
            fade_in: c.fade_in.filter(|f| crate::fades::problem(f).is_none()),
            fade_out: c.fade_out.filter(|f| crate::fades::problem(f).is_none()),
            elastic_wave: c.elastic_wave,
        });
        if audio.is_some() && !GAIN.contains(&c.gain_db) {
            warnings.push(format!(
                "{label}: gain {:.1} dB set to the nearest of -100..30 dB",
                c.gain_db
            ));
        }
        if !c.video && audio.is_none() {
            warnings.push(format!("{label}: {} has no audio; left out", m.name));
            continue;
        }
        let name = (!c.name.is_empty() && c.name != m.name && c.name != c.media.file_name)
            .then(|| c.name.clone());
        let takes = m.info.video.is_some();
        let (effects, picture) = imported_picture(c, takes, p.frame_size(), warnings);
        let effects = carry(&effects, c.source_in);
        let id = clip_id(p, &c.id);
        clips.push(id.clone());
        made.insert(c.key, (id.clone(), track_of(&c.track)));
        if let Some(i) = p.media.iter().position(|x| x.id == m.id)
            && p.media[i].remote_versions.is_empty()
        {
            p.media[i].remote_versions = c.remote_versions.clone();
        }
        let own = picture.as_ref().and_then(|x| x.grade.as_ref());
        let versions =
            (c.versions.clone()).map(|v| ops::grade_versions::imported(p, &m.id, v, own));
        let clip_markers = ops::build_markers(
            p,
            c.markers
                .iter()
                .map(|k| ops::NewMarker {
                    kept: k.id.clone().filter(|_| keep_ids),
                    at: k.at,
                    duration: k.duration,
                    name: k.name.clone(),
                    color: Some(k.color.clone()),
                    note: k.note.clone(),
                    keywords: k.keywords.clone(),
                })
                .collect(),
        )?;
        let clip = Clip {
            id,
            media: m.id.clone(),
            start,
            duration,
            source_in,
            phase: c.source_rest,
            video: c.video,
            audio,
            enabled: c.enabled,
            name,
            effects,
            generator: None,
            title: None,
            adjustment: false,
            picture: picture.map(Into::into),
            compound: None,
            speed: c.speed.clone(),
            retime: c.retime,
            color: color(c),
            render_cache: crate::model::ClipCache::Auto,
            link: c.link.map(|l| links.of(l)),
            linked_at: c.link.and(c.linked_at),
            color_group: c.color_group.clone().filter(|_| keep_ids),
            angle: None,
            versions,
            takes: c.takes.clone().filter(|_| keep_ids),
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: clip_markers,
        };
        put_imported(p, &track_of(&c.track), c.layer, clip);
        placed.insert(track_of(&c.track));
    }
    for id in &placed {
        if let Some(track) = p.track_mut(id) {
            track.sort();
            for l in &mut track.layers {
                l.sort_by_key(|c| c.start);
            }
        }
    }
    ops::linked::link_blocks(p, &clips);
    let renamed_follows: HashMap<String, String> = t
        .clips
        .iter()
        .filter_map(|c| Some((c.id.clone()?, made.get(&c.key)?.0.clone())))
        .collect();
    ops::motion::remap_follows(p, &clips, t.grade.is_some(), &renamed_follows);
    if !t.has_audio_tracks {
        let pictures: Vec<String> = clips
            .iter()
            .filter(|id| {
                p.find_clip(id).is_some_and(|(ti, ci)| {
                    let c = &p.tracks[ti].clips[ci];
                    c.video && !c.is_block()
                })
            })
            .cloned()
            .collect();
        let sounds = ops::linked::with_sound(p, pictures.clone(), &ops::Source::default())?;
        clips.extend(sounds.into_iter().skip(pictures.len()));
    }
    for x in &t.transitions {
        let side = |k: Option<usize>| match k {
            None => Some(None),
            Some(k) => made.get(&k).map(Some),
        };
        let (Some(from), Some(to)) = (side(x.from), side(x.to)) else {
            continue;
        };
        let track = match (from, to) {
            (Some(f), Some(g)) if f.1 != g.1 => continue,
            (_, Some(g)) => &g.1,
            (Some(f), None) => &f.1,
            (None, None) => continue,
        };
        let id = match x
            .id
            .clone()
            .filter(|id| keep_ids && taken.insert(id.clone()))
        {
            Some(id) => id,
            None => p.alloc_transition_id(),
        };
        p.track_mut(track)
            .expect("made above")
            .transitions
            .push(Transition {
                id,
                from: from.map(|f| f.0.clone()),
                to: to.map(|g| g.0.clone()),
                before: x.before,
                after: x.after,
                otio: x.otio.clone().into(),
            });
    }
    let dropped = otio::transitions::prune(p);
    if dropped > 0 {
        warnings.push(otio::transitions::dropped(dropped));
    }
    let markers = t
        .markers
        .iter()
        .map(|k| ops::NewMarker {
            kept: k.id.clone().filter(|_| keep_ids),
            at: offset + k.at,
            duration: k.duration,
            name: k.name.clone(),
            color: Some(k.color.clone()),
            note: k.note.clone(),
            keywords: k.keywords.clone(),
        })
        .collect();
    let markers = ops::add_markers(p, markers)?;
    Ok((clips, markers))
}

#[derive(Debug, Clone, Copy, Default)]
struct Lookup<'a> {
    base: Option<&'a Path>,
    dirs: &'a [PathBuf],
    played: &'a [String],
}

fn nested_media(
    p: &mut Project,
    clips: &[otio::ImportedClip],
    env: &dyn Env,
    at: Lookup,
) -> Result<MediaIds> {
    let among: Vec<&Media> = p
        .media
        .iter()
        .filter(|m| at.played.contains(&m.id))
        .collect();
    let mut ids: MediaIds = clips
        .iter()
        .filter(|c| !c.is_block())
        .filter_map(|c| {
            let m = otio::same_media(&c.media, &among)?;
            Some((media_key(c), m.id.clone()))
        })
        .collect();
    let others = clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, _) = find_media(p, others, env, at.dirs, false)?;
    ids.extend(found);
    Ok(ids)
}

fn stack_imported(
    stack: &Value,
    video: Option<bool>,
    base: Option<&Path>,
    fallback_fps: Rational,
) -> Result<otio::Imported> {
    let kind = video.map(|v| if v { "Video" } else { "Audio" });
    let tracks: Vec<Value> = stack["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| kind.is_none_or(|k| t["kind"] == k))
        .cloned()
        .collect();
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": stack["name"],
        "global_start_time": {
            "OTIO_SCHEMA": "RationalTime.1",
            "value": 0.0,
            "rate": fallback_fps.as_f64(),
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": tracks,
            "markers": stack["markers"],
        },
    });
    let mut t = otio::import(&doc, base)?;
    if video == Some(true) {
        t.has_audio_tracks = true;
        t.clips.retain(|c| c.video);
    }
    Ok(t)
}

fn unpack_compound(
    p: &mut Project,
    cid: &str,
    env: &dyn Env,
    at: Lookup,
    depth: usize,
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let Some(k) = p.compound(cid).cloned() else {
        return Ok(());
    };
    if !k.tracks.is_empty() {
        return Ok(());
    }
    let Some(kept) = k.kept_otio.as_ref() else {
        return Ok(());
    };
    let mut t = stack_imported(kept, None, at.base, k.fps)?;
    if t.clips.is_empty() {
        return Ok(());
    }
    let mut played = otio::played_by(p, &k);
    for m in at.played {
        if !played.contains(m) {
            played.push(m.clone());
        }
    }
    let at = Lookup {
        played: &played,
        ..at
    };
    let ids = nested_media(p, &t.clips, env, at)?;
    let mut inner = Project::new(crate::model::Settings {
        fps: k.fps,
        drop_frame: k.counts_drop_frame(),
        ..p.flat_settings()
    });
    inner.media = std::mem::take(&mut p.media);
    inner.compounds = std::mem::take(&mut p.compounds);
    inner.next_id = p.next_id.clone();
    at_project_rate(&inner, &mut t, &ids);
    for s in &mut t.tracks {
        s.automation = Default::default();
        s.automation_armed = false;
    }
    let empty_tracks = HashMap::new();
    let ready = add_tracks(&mut inner, &t, true).and_then(|()| {
        place_imported(
            &mut inner,
            &t,
            &ids,
            PlaceOpts {
                offset: 0,
                tracks: &empty_tracks,
                keep_ids: false,
                reuse_compounds: false,
                compounds: imported_compounds,
            },
            warnings,
        )
    });
    p.media = std::mem::take(&mut inner.media);
    p.compounds = std::mem::take(&mut inner.compounds);
    p.next_id = inner.next_id;
    ready?;
    let children: Vec<String> = inner
        .tracks
        .iter()
        .flat_map(|tr| &tr.clips)
        .filter_map(|c| c.compound.clone())
        .collect();
    let tracks: Vec<Track> = inner
        .tracks
        .into_iter()
        .filter(|tr| k.multicam || !tr.clips.is_empty())
        .collect();
    let inner_end = ops::compound::end_of(&tracks);
    if let Some(target) = p.compound_mut(cid) {
        target.tracks = tracks.into();
        target.frames = target.frames.max(inner_end);
        for m in inner.markers {
            let same = target.markers.iter().any(|x| {
                x.at == m.at
                    && x.duration == m.duration
                    && x.name == m.name
                    && x.color == m.color
                    && x.note == m.note
            });
            if !same {
                target.markers.push(m);
            }
        }
    }
    if depth > 0 {
        let mut seen = HashSet::new();
        for child_id in children {
            if seen.insert(child_id.clone())
                && let Err(e) = unpack_compound(
                    p,
                    &child_id,
                    env,
                    at,
                    depth - 1,
                    imported_compounds,
                    warnings,
                )
            {
                let label = p
                    .compound(&child_id)
                    .map(|ck| ck.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(child_id);
                warnings.push(format!(
                    "{label}: its clips weren't found, so it plays as a gap: {}",
                    e.message
                ));
            }
        }
    }
    Ok(())
}

fn fill_contents(
    p: &mut Project,
    ids: &[String],
    env: &dyn Env,
    at: Lookup,
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) {
    let ids: HashSet<&String> = ids.iter().collect();
    let mut seen = HashSet::new();
    let pending: Vec<(String, String)> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| ids.contains(&c.id))
        .filter_map(|c| {
            let cid = c.compound.as_ref()?;
            let k = p.compound(cid)?;
            (k.tracks.is_empty() && k.kept_otio.is_some() && seen.insert(cid.clone()))
                .then(|| (cid.clone(), p.clip_name(c).unwrap_or_else(|| c.id.clone())))
        })
        .collect();
    for (cid, label) in pending {
        if let Err(e) = unpack_compound(p, &cid, env, at, 8, imported_compounds, warnings) {
            warnings.push(format!(
                "{label}: its clips weren't found, so it plays as a gap: {}",
                e.message
            ));
        }
    }
}

fn automation_pick(
    p: &Project,
    playhead: Option<i64>,
    at: Option<&OneOrMany<TimeSpec>>,
    range: Option<&crate::time::RangeSpec>,
) -> Result<ops::automation::Pick> {
    match (at, range) {
        (Some(_), Some(_)) => Err(Error::usage("give `at` or `range`, not both")),
        (None, Some(r)) => Ok(ops::automation::Pick::Range(ctx(p, playhead).range(r)?)),
        (Some(a), None) => {
            let mut frames = (a.to_vec().iter())
                .map(|t| resolve(p, t, playhead))
                .collect::<Result<Vec<_>>>()?;
            frames.sort_unstable();
            frames.dedup();
            Ok(ops::automation::Pick::At(frames))
        }
        (None, None) => Ok(ops::automation::Pick::All),
    }
}

fn marked_span(
    p: &Project,
    playhead: Option<i64>,
    range: Option<&crate::time::RangeSpec>,
) -> Result<(i64, i64)> {
    match range {
        Some(range) => Ok(ctx(p, playhead).range(range)?),
        None => match (p.marks.mark_in, p.marks.mark_out) {
            (None, None) => Err(Error::usage("set In or Out, or give `range`")),
            (a, b) => Ok((a.unwrap_or(0), b.unwrap_or(p.end()))),
        },
    }
}

fn decompose(
    p: &mut Project,
    id: &str,
    env: &dyn Env,
    (at, import): (Lookup, bool),
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>> {
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks[ti].locked && !import {
        return Err(Error::invalid(format!(
            "track {} is locked",
            p.tracks[ti].id
        )));
    }
    let cid = p.tracks[ti].clips[ci]
        .compound
        .clone()
        .ok_or_else(|| Error::invalid(format!("{id} isn't a compound clip")))?;
    if !import {
        for pid in p.tied(id) {
            if let Some((pi, _)) = p.find_clip(&pid)
                && p.tracks[pi].locked
            {
                return Err(Error::invalid(format!(
                    "track {} is locked",
                    p.tracks[pi].id
                )));
            }
        }
    }
    if p.compound(&cid)
        .is_some_and(|k| k.tracks.is_empty() && k.kept_otio.is_some())
    {
        unpack_compound(p, &cid, env, at, 8, imported_compounds, warnings)?;
    }
    let (block, made) = ops::compound::unnest(p, id, ops::compound::Lay::InPlace, warnings)?;
    finish_decompose(id, &block, warnings);
    Ok(made)
}

fn finish_decompose(id: &str, block: &Clip, warnings: &mut Vec<String>) {
    if let Some(e) = &block.effects {
        warnings.push(format!(
            "{id}'s own effects were dropped: {}",
            e.names().join(", ")
        ));
    }
    if block.picture.as_ref().is_some_and(|x| !x.is_usual()) {
        warnings.push(format!("{id}'s own picture settings were dropped"));
    }
}

fn import_timeline(p: &mut Project, import: &Import, env: &dyn Env) -> Result<Value> {
    let Import {
        path,
        doc,
        mode,
        bin: timeline_bin,
        name: new_name,
        search,
        unpack,
        write,
        flatten,
        adopt_rate,
    } = *import;
    if mode == ImportMode::New && !ops::has_bin(p, timeline_bin) {
        return Err(Error::not_found(format!(
            "no bin {timeline_bin:?}; add it with bins.add"
        )));
    }
    if flatten && mode == ImportMode::Compound {
        return Err(Error::usage(
            "flatten decomposes compound clips: it can't import as one",
        ));
    }
    let (doc, file) = match (path, doc) {
        (Some(path), None) => {
            let file = env.open_timeline(path, unpack, write)?;
            let doc = serde_json::from_str::<Value>(&file.text).map_err(|e| {
                Error::usage(format!("{}: not an OTIO (JSON) file: {e}", path.display()))
            })?;
            (doc, Some(file))
        }
        (None, Some(doc)) => (doc.clone(), None),
        _ => {
            return Err(Error::usage(
                "timeline.import needs exactly one of `path` and `otio`",
            ));
        }
    };
    let base = file.as_ref().map(|f| f.base.as_path());
    let mut t = otio::import(&doc, base)?;
    let stem = path
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned());
    let name = match (t.name.as_str(), &stem) {
        ("", Some(stem)) => stem.clone(),
        (name, _) => name.to_string(),
    };
    let new_name = match (new_name.map(str::trim), &stem, t.name.trim()) {
        (Some(named), ..) => named.to_string(),
        (None, Some(stem), _) => stem.clone(),
        (None, None, "") => p.next_timeline_name(),
        (None, None, own) => own.to_string(),
    };
    if mode == ImportMode::New {
        ops::timelines::free_name(p, &new_name, None)?;
    }
    let meta = t.project.take();
    let wanted = meta
        .as_ref()
        .map(|meta| wanted_media(meta, &t, mode == ImportMode::Media));
    if mode == ImportMode::Compound {
        let warnings = std::mem::take(&mut t.warnings);
        t = otio::import(&otio::as_compound(&doc, &name)?, base)?;
        t.warnings = warnings;
    }
    let bundle = file.as_ref().and_then(|f| f.bundle.clone());
    let pool = meta
        .as_ref()
        .is_some_and(|m| mode == ImportMode::Media && !m.media.is_empty());
    let empties = matches!(mode, ImportMode::Replace | ImportMode::New) && t.warnings.is_empty();
    if t.clips.is_empty() && !pool && !empties {
        return Err(Error::invalid(format!(
            "nothing to import: the timeline has no clips{}",
            if t.warnings.is_empty() {
                String::new()
            } else {
                format!(" ({})", t.warnings.join("; "))
            }
        )));
    }
    let mut warnings = t.warnings.clone();
    if let Some(b) = bundle.as_ref().filter(|b| !b.unpacked) {
        warnings.push(format!(
            "the media weren't probed: a dry run doesn't unpack the bundle's {} file(s) into {}",
            b.files,
            b.folder.display()
        ));
        return Ok(json!({
            "name": name,
            "fps": t.fps,
            "clips": [],
            "media": [],
            "markers": [],
            "clips_in_file": t.clips.len(),
            "bundle": b,
            "warnings": warnings,
        }));
    }

    let mut dirs = search.to_vec();
    if let Some(b) = &bundle {
        dirs.push(b.folder.clone());
    }
    let at = Lookup {
        base,
        dirs: &dirs,
        ..Lookup::default()
    };
    let (ids, media) = match (&meta, &wanted) {
        (Some(meta), Some(wanted)) => {
            let bin = stem.as_deref().unwrap_or(&name).trim().replace('/', "-");
            let bin = if bin.is_empty() {
                "Imported".into()
            } else {
                bin
            };
            let kept = join_pool(p, meta, wanted, &bin)?;
            let mut ids = MediaIds::new();
            for c in t.clips.iter().filter(|c| !c.is_block()) {
                if let Some(id) = c.media_id.as_ref().and_then(|id| kept.get(id)) {
                    ids.insert(media_key(c), id.clone());
                }
            }
            let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
            let (found, mut media) = find_media(p, others, env, &dirs, search.is_empty())?;
            ids.extend(found);
            for id in kept.into_values() {
                if !media.contains(&id) {
                    media.push(id);
                }
            }
            (ids, media)
        }
        _ => find_media(p, &t.clips, env, &dirs, search.is_empty())?,
    };
    if mode == ImportMode::Media {
        let mut media = media;
        compound_media(p, &t, env, at, &mut media)?;
        return Ok(json!({
            "name": name,
            "fps": p.fps(),
            "clips": [],
            "media": media,
            "markers": [],
            "warnings": warnings,
        }));
    }

    let kept = p.timelines.is_empty() && p.compound_path.is_empty() && mode != ImportMode::New;
    if kept {
        p.keep_sheet();
    }
    if mode == ImportMode::Replace {
        for track in &mut p.tracks {
            track.clips.clear();
        }
        p.markers.clear();
        p.marks = Default::default();
    }
    let made = mode == ImportMode::New;
    if made {
        ops::compound::close_all(p)?;
        let new = p.new_timeline(new_name, timeline_bin.to_string());
        p.add_timeline(new);
    }
    let empty = p.tracks.iter().all(|t| t.clips.is_empty());
    if empty {
        if p.settings.auto_format
            && let Some(v) = t
                .clips
                .iter()
                .filter(|c| !c.is_block())
                .find_map(|c| p.media(&ids[&media_key(c)])?.info.video.clone())
        {
            adopt_size(p, &v);
        }
        if p.compound_path.is_empty() {
            let drop = t.clips.iter().filter(|c| !c.is_block()).any(|c| {
                p.media(&ids[&media_key(c)])
                    .and_then(|m| m.info.timecode)
                    .is_some_and(|tc| tc.drop_frame)
            });
            let alone = p.timelines.len() <= usize::from(made) + usize::from(kept);
            let drop = drop && t.fps.has_drop_frame();
            match p.timeline_mut().and_then(|t| t.own.as_mut()) {
                Some(own) if adopt_rate => {
                    own.fps = t.fps;
                    own.drop_frame |= drop;
                }
                Some(_) => {}
                None if adopt_rate && alone => {
                    let rate = p.settings.fps;
                    p.settings.set_fps(t.fps);
                    p.settings.drop_frame |= drop;
                    groups_to_rate(p, rate);
                }
                None => {}
            }
            p.set_start_tc(t.start_tc);
            if let Some(grade) = t.grade.clone()
                && !grade.is_usual(p.frame_size())
                && let Some(open) = p.timeline_mut()
            {
                open.grade = Some(grade);
            }
            if let Some(buses) = t.buses.clone()
                && let Some(open) = p.timeline_mut()
            {
                open.buses = Some(buses);
                open.monitor = t.monitor.clone();
            }
            if !t.vcas.is_empty()
                && let Some(open) = p.timeline_mut()
            {
                open.vcas = t.vcas.clone();
                let vcas = t.vcas.as_slice();
                let gone = |on: &Option<String>| {
                    (on.as_deref()).is_some_and(|v| crate::model::Vca::position(vcas, v).is_none())
                };
                for b in open.buses.iter_mut().flatten().filter(|b| gone(&b.vca)) {
                    b.vca = None;
                }
                for x in p.tracks.iter_mut().filter(|x| gone(&x.vca)) {
                    x.vca = None;
                }
            }
            if t.automation
                && let Some(open) = p.timeline_mut()
            {
                open.automation = true;
            }
            p.settings.auto_format = false;
        }
    }
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    ops::compound::check_imported_no_cycle(p, &t.clips)?;
    frames_kept(p, &mut t, &ids);
    let offset = if empty { 0 } else { p.end() };
    add_tracks(p, &t, empty)?;
    let mut imported_compounds = HashMap::new();
    let empty_tracks = HashMap::new();
    let (mut clips, markers) = place_imported(
        p,
        &t,
        &ids,
        PlaceOpts {
            offset,
            tracks: &empty_tracks,
            keep_ids: false,
            reuse_compounds: false,
            compounds: &mut imported_compounds,
        },
        &mut warnings,
    )?;
    let mut pending = compounds_among(p, &clips);
    while flatten && !pending.is_empty() {
        let mut next = Vec::new();
        for id in pending {
            if p.find_clip(&id).is_none() {
                continue;
            }
            let mut gone = vec![id.clone()];
            gone.extend(p.tied(&id));
            let made = decompose(
                p,
                &id,
                env,
                (at, true),
                &mut imported_compounds,
                &mut warnings,
            )?;
            clips.retain(|c| !gone.contains(c));
            next.extend(compounds_among(p, &made));
            clips.extend(made);
        }
        pending = next;
    }
    if mode == ImportMode::Compound || flatten && compounds_among(p, &clips).is_empty() {
        warnings.retain(|w| !w.starts_with(otio::COMPOUNDS_KEPT));
    }
    ops::compound::check_clips_no_cycle(p, &clips)?;
    fill_contents(p, &clips, env, at, &mut imported_compounds, &mut warnings);
    ops::nested::adopted(p, timeline_bin);
    if empty {
        let (i, o) = (t.marks.mark_in, t.marks.mark_out);
        if !matches!((i, o), (Some(i), Some(o)) if i >= o) {
            p.marks = crate::model::Marks {
                mark_in: i.filter(|&i| i >= 0),
                mark_out: o.filter(|&o| o > 0),
                audio: None,
            };
        }
    }
    let mut result = json!({
        "name": name,
        "fps": p.fps(),
        "clips": clips,
        "media": media,
        "markers": markers,
        "warnings": warnings,
    });
    if let Some(b) = bundle {
        result["bundle"] = json!(b);
    }
    Ok(result)
}

fn compounds_among(p: &Project, ids: &[String]) -> Vec<String> {
    let all: HashSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.compound.is_some())
        .map(|c| c.id.as_str())
        .collect();
    ids.iter()
        .filter(|id| all.contains(id.as_str()))
        .cloned()
        .collect()
}

fn same_file(r: &otio::MediaRef, m: &Media) -> bool {
    r.paths.contains(&m.path) && r.sequence.is_some() == m.sequence.is_some()
}

fn wanted_media(meta: &otio::ProjectMeta, t: &otio::Imported, all: bool) -> HashSet<String> {
    let by_id: HashMap<&str, &Media> = meta.media.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut agree: HashMap<&str, bool> = HashMap::new();
    for c in t.clips.iter().filter(|c| !c.is_block()) {
        if let Some(m) = c.media_id.as_deref().and_then(|id| by_id.get(id)) {
            let same = same_file(&c.media, m);
            agree
                .entry(&m.id)
                .and_modify(|a| *a &= same)
                .or_insert(same);
        }
    }
    meta.media
        .iter()
        .filter(|m| agree.get(m.id.as_str()).copied().unwrap_or(all))
        .map(|m| m.id.clone())
        .collect()
}

fn join_pool(
    p: &mut Project,
    meta: &otio::ProjectMeta,
    wanted: &HashSet<String>,
    bin: &str,
) -> Result<HashMap<String, String>> {
    let mut ids = HashMap::new();
    let mut files = PoolFiles::of(p);
    for m in meta.media.iter().filter(|m| wanted.contains(&m.id)) {
        let matte = (m.matte.as_ref()).map(|x| crate::model::Matte {
            of: x.of.as_ref().and_then(|of| ids.get(of).cloned()),
        });
        let same = match m.subclip {
            Some(s) => p
                .media
                .iter()
                .find(|x| x.path == m.path && x.subclip.is_some_and(|own| own.same_part(s))),
            None => files.find(p, (&m.path, &m.sequence), matte.as_ref()),
        };
        let bin = match m.bin.as_str() {
            "" => bin.to_string(),
            own => format!("{bin}/{own}"),
        };
        let id = match same {
            Some(x) if x.removed => {
                let id = x.id.clone();
                ops::add_bin(p, &bin)?;
                let x = p.media.iter_mut().find(|x| x.id == id).expect("found");
                x.removed = false;
                x.bin = bin;
                id
            }
            Some(x) => x.id.clone(),
            None => {
                ops::add_bin(p, &bin)?;
                first_video_sets_format(p, &m.info);
                let id = p.alloc_media_id();
                let markers = (m.markers.iter())
                    .map(|k| Marker {
                        id: p.alloc_marker_id(),
                        ..k.clone()
                    })
                    .collect();
                p.media.push(Media {
                    id: id.clone(),
                    markers,
                    bin,
                    proxy: None,
                    removed: false,
                    matte,
                    ..m.clone()
                });
                files.note(p, p.media.len() - 1);
                id
            }
        };
        ids.insert(m.id.clone(), id);
    }
    Ok(ids)
}

fn compound_media(
    p: &mut Project,
    t: &otio::Imported,
    env: &dyn Env,
    at: Lookup,
    media: &mut Vec<String>,
) -> Result<()> {
    for c in &t.clips {
        let Some(k) = &c.compound else { continue };
        let inner = stack_imported(&k.stack, Some(c.video), at.base, k.fps)?;
        let (_, found) = find_media(p, &inner.clips, env, at.dirs, false)?;
        for id in found {
            if !media.contains(&id) {
                media.push(id);
            }
        }
        compound_media(p, &inner, env, at, media)?;
    }
    Ok(())
}

fn put_imported(p: &mut Project, track: &str, layer: usize, clip: Clip) {
    let t = p.track_mut(track).expect("made above");
    if layer == 0 {
        t.clips.push(clip);
        return;
    }
    while t.layers.len() < layer {
        t.layers.push(SharedVec::new());
    }
    t.layers[layer - 1].push(clip);
}

fn add_tracks(p: &mut Project, t: &otio::Imported, settings: bool) -> Result<()> {
    let mut needed: Vec<&str> = t.clips.iter().map(|c| c.track.as_str()).collect();
    needed.extend(t.tracks.iter().map(|t| t.id.as_str()));
    needed.sort_by_key(|id| (!id.starts_with('V'), id[1..].parse::<usize>().unwrap_or(0)));
    needed.dedup();
    for id in needed {
        ops::ensure_track(p, id)?;
    }
    if settings {
        for s in &t.tracks {
            if let Some(track) = p.track_mut(&s.id) {
                track.locked = s.locked;
                track.muted = s.muted;
                track.solo = s.solo;
                track.solo_safe = s.solo_safe;
                track.format = s.format;
                track.volume_db = s.volume_db.clamp(
                    *crate::validate::FADER.start(),
                    *crate::validate::FADER.end(),
                );
                track.voice_isolation = s
                    .voice_isolation
                    .filter(|v| ops::ISOLATION.contains(&v.amount));
                track.video_enabled = s.video_enabled;
                track.render_cache = s.render_cache;
                track.sync_lock = s.sync_lock;
                track.auto_select = s.auto_select;
                track.color = s.color.clone();
                track.position_lock = s.position_lock;
                track.name = s.name.clone();
                track.dialogue_leveler = s.dialogue_leveler;
                track.duck = s.duck.clone();
                track.inserts.clone_from(&s.inserts);
                track.effects_in = s.effects_in;
                track.effects_order = s.effects_order;
                track.trim_db = s.trim_db;
                track.polarity = s.polarity;
                track.dynamics = s.dynamics.clone();
                track.equalizer = s.equalizer.clone();
                track.pan = s.pan;
                track.pan_on = s.pan_on;
                track.automation = s.automation.clone();
                track.automation_armed = s.automation_armed;
                track.monitor = s.monitor;
                track.adc = s.adc;
            }
        }
        let buses = p.buses().into_owned();
        let vcas = p.vcas().to_vec();
        for s in &t.tracks {
            if let Some(track) = p.track_mut(&s.id) {
                track.vca =
                    (s.vca.clone()).filter(|v| crate::model::Vca::position(&vcas, v).is_some());
                let mut outputs: Vec<String> = Vec::new();
                for o in &s.outputs {
                    let known = crate::model::Bus::position(&buses, o).is_some();
                    if known && !outputs.contains(o) && outputs.len() < crate::model::OUTPUTS_MOST {
                        outputs.push(o.clone());
                    }
                }
                track.outputs = outputs;
                track.sends = Vec::new();
                for send in &s.sends {
                    track.sends.push(send.clone());
                    if ops::buses::sends_problem(&buses, track).is_some() {
                        track.sends.pop();
                    }
                }
            }
        }
        crate::duck::tidy(p);
        crate::dynamics::tidy(p);
    }
    Ok(())
}

pub fn open_otio(
    doc: &Value,
    base: Option<&Path>,
    env: &dyn Env,
) -> Result<Option<(Project, Vec<String>)>> {
    let mut t = otio::import(doc, base)?;
    let Some(meta) = t.project.take() else {
        return Ok(None);
    };
    let mut p = Project::new(meta.settings);
    p.next_id = meta.next_id;
    p.media = meta.media.into();
    p.bins = meta.bins;
    p.groups = meta.groups;
    p.color_groups = meta.color_groups;
    for g in &mut p.color_groups {
        g.grades_mut().for_each(crate::model::Grade::unshared);
    }
    p.tape_marks = meta.tape_marks;
    let mut timelines = meta.timelines;
    for t in &mut timelines {
        t.grade.iter_mut().for_each(crate::model::Grade::unshared);
    }
    p.timelines = timelines.into();
    p.recent = meta.recent;
    p.compounds = meta.compounds.into();
    if p.timeline().is_none() {
        let name = match t.name.trim() {
            "" => p.next_timeline_name(),
            own => own.to_string(),
        };
        let timeline = p.new_timeline(name, String::new());
        p.recent.insert(0, timeline.id.clone());
        p.timelines.push(timeline);
    }
    p.check_out();
    ops::nested::synced(&mut p);
    p.subtitles = meta.subtitles.into();
    p.set_start_tc(t.start_tc);
    let mut warnings = t.warnings.clone();
    let mut ids = MediaIds::new();
    for c in t.clips.iter().filter(|c| !c.is_block()) {
        let named = c.media_id.as_deref().and_then(|id| p.media(id));
        if let Some(m) = named.filter(|m| same_file(&c.media, m)) {
            ids.insert(media_key(c), m.id.clone());
        }
    }
    let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, _) = find_media(&mut p, others, env, &[], false)?;
    ids.extend(found);
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    frames_kept(&p, &mut t, &ids);
    add_tracks(&mut p, &t, true)?;
    let mut imported_compounds = seeded_compounds(&p);
    let empty_tracks = HashMap::new();
    let (clips, _) = place_imported(
        &mut p,
        &t,
        &ids,
        PlaceOpts {
            offset: 0,
            tracks: &empty_tracks,
            keep_ids: true,
            reuse_compounds: true,
            compounds: &mut imported_compounds,
        },
        &mut warnings,
    )?;
    fill_contents(
        &mut p,
        &clips,
        env,
        Lookup {
            base,
            ..Lookup::default()
        },
        &mut imported_compounds,
        &mut warnings,
    );
    p.marks = t.marks.clone();
    ops::nested::adopted(&mut p, "");
    ops::nested::synced(&mut p);
    ops::takes::kept(&mut p, &mut warnings);
    let problems = validate::violations(&p);
    if !problems.is_empty() {
        return Err(Error::invalid(format!(
            "the file's project is inconsistent: {}",
            problems.join("; ")
        )));
    }
    Ok(Some((p, warnings)))
}

pub fn project_from_otio(
    path: &Path,
    format: &Format,
    write: bool,
    env: &dyn Env,
) -> Result<(Project, Vec<String>)> {
    let file = env.open_timeline(path, None, write)?;
    let doc = serde_json::from_str::<Value>(&file.text)
        .map_err(|e| Error::usage(format!("{}: not an OTIO (JSON) file: {e}", path.display())))?;
    if otio::holds_project(&doc) {
        if !format.is_empty() {
            return Err(Error::usage(format!(
                "{} holds a vidcut project, with its own format: leave out the format",
                path.display()
            )));
        }
        if let Some(opened) = open_otio(&doc, Some(&file.base), env)? {
            return Ok(opened);
        }
    }
    let first = Format {
        drop_frame: None,
        ..format.clone()
    };
    let mut p = Project::new(first.settings()?);
    let import = Import {
        path: Some(path),
        doc: None,
        mode: ImportMode::New,
        bin: "",
        name: None,
        search: &[],
        unpack: None,
        write,
        flatten: false,
        adopt_rate: format.fps.is_none(),
    };
    let result = import_timeline(&mut p, &import, env)?;
    if let Some(d) = format.drop_frame {
        set_drop_frame(&mut p, d)?;
    }
    let mut warnings: Vec<String> =
        serde_json::from_value(result["warnings"].clone()).unwrap_or_default();
    let dropped = otio::transitions::prune(&mut p);
    if dropped > 0 {
        warnings.push(otio::transitions::dropped(dropped));
    }
    ops::nested::synced(&mut p);
    let problems = validate::violations(&p);
    if !problems.is_empty() {
        return Err(Error::internal(format!(
            "the imported project breaks invariants (a vidcut bug): {}",
            problems.join("; ")
        )));
    }
    Ok((p, warnings))
}

pub type Models = (Vec<crate::model::Retime>, Vec<crate::model::Upscaler>);

pub fn models_used(p: &Project) -> Models {
    let clips: Vec<String> = p
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
        .collect();
    let media = otio::used_media(p, None);
    let mut retimes = ops::ai_retimes(p, &clips);
    for r in ops::smooth_retimes(p) {
        if !retimes.contains(&r) {
            retimes.push(r);
        }
    }
    (
        retimes,
        ops::ai_upscalers(p, &media, &ops::UpscaleSet::default()),
    )
}

pub fn models_after(
    p: &Project,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
) -> Result<Models> {
    let mut working = p.clone();
    let mut pg = match uses_powergrades(request) {
        true => env.load_powergrades()?,
        false => crate::model::PowerGrades::default(),
    };
    match request {
        Request::Apply { commands, .. } => {
            batch(&mut working, &mut pg, commands, env, playhead, true, None)?;
        }
        _ => {
            mutate(&mut working, &mut pg, request, env, playhead, true)?;
        }
    }
    let (retimes, upscalers) = models_used(p);
    let (after, scaled) = models_used(&working);
    Ok((
        after.into_iter().filter(|r| !retimes.contains(r)).collect(),
        scaled
            .into_iter()
            .filter(|u| !upscalers.contains(u))
            .collect(),
    ))
}

pub type SubjectLook = (Media, Subject, Look, bool);

fn close_up_at(p: &Project, at: Option<&TimeSpec>, playhead: Option<i64>) -> Result<i64> {
    let at = match at {
        Some(t) => Some(resolve(p, t, playhead)?),
        None => playhead,
    };
    match p.marks.is_empty() {
        true => need(at, "at"),
        false => Ok(at.unwrap_or(0)),
    }
}

fn close_up_look(p: &Project, clip: &Clip) -> Option<(Media, Look, [f64; 4])> {
    let media = p.media(&clip.media)?.clone();
    let v = media.info.video.as_ref()?;
    let sar = (v.sar[0], v.sar[1]);
    let frame = (p.width(), p.height());
    let fit = crate::place::mapped(p.scaling(), (v.width, v.height), sar, v.rotation, frame);
    let clock = crate::render::FileClock::of(p, clip);
    let first = clock.file(clip.source_at(clip.start));
    let look = subject_look(&media, clock.rate(p.fps().as_f64()), (first, first + 1));
    Some((media, look, fit))
}

fn close_up_framing(
    env: &dyn Env,
    p: &Project,
    clip: &Clip,
    zoom: f64,
    download: bool,
) -> Result<ops::close_up::Framing> {
    let size = p.frame_size();
    let Some((media, look, fit)) = close_up_look(p, clip) else {
        return Ok(ops::close_up::framing(&[], [0.0; 4], size, zoom));
    };
    let found = env.subjects(&media, Subject::Face, look, download)?;
    let faces = found.found.first().map_or(&[][..], Vec::as_slice);
    Ok(ops::close_up::framing(faces, fit, size, zoom))
}

pub fn close_up_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<SubjectLook> {
    let Request::EditCloseUp { at, download, .. } = request else {
        return Vec::new();
    };
    let at = close_up_at(p, at.as_ref(), playhead).ok();
    let clip = at.and_then(|at| ops::close_up::target(p, at).ok().flatten());
    let look = clip.and_then(|c| close_up_look(p, &c));
    look.map(|(media, look, _)| (media, Subject::Face, look, *download))
        .into_iter()
        .collect()
}

fn subject_look(media: &Media, fps: f64, frames: (i64, i64)) -> Look {
    let seen = if media.is_still() { (0, 1) } else { frames };
    crate::motion::look(media.origin(), fps, seen)
}

fn track_start(
    p: &Project,
    id: &str,
    (tracker, k, frame): (&str, u32, Option<i64>),
    playhead: Option<i64>,
    (way, length): (crate::model::TrackWay, Option<u32>),
) -> Result<(
    Media,
    ops::motion::Start,
    RenderPlan,
    crate::analysis::Follow,
)> {
    let frame = comp_frame(p, id, frame, playhead).ok_or_else(|| {
        Error::usage("motion.track needs `frame` (--frame): there is no playhead")
    })?;
    let start = ops::motion::start(p, id, (tracker, k), (frame, length))?;
    let media = p.clip(id).and_then(|c| p.media(&c.media)).cloned();
    let media = media.ok_or_else(|| Error::not_found(format!("{id} has no media")))?;
    let plan = crate::render::node_input(p, id, tracker)?;
    let (lo, hi) = start.reach.unwrap_or(start.frames);
    let follow = crate::analysis::Follow {
        at: start.frame - start.base,
        frames: (lo - start.base, hi - start.base),
        area: start.bounds.map(|v| v as f32),
        backward: way.backward(),
        forward: way.forward(),
        point: start.point.clone(),
        from: (start.select)
            .filter(|s| *s != start.frame)
            .map(|s| s - start.base),
    };
    Ok((media, start, plan, follow))
}

pub type TrackLook = (Media, RenderPlan, crate::analysis::Follow, bool);

pub fn still_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<RenderPlan> {
    let Request::GalleryGrab { at, .. } = request else {
        return Vec::new();
    };
    let t = time_or_playhead(p, at.as_ref(), playhead).ok().flatten();
    let t = t.filter(|t| ops::gallery::color_clip(p, *t).is_some());
    let t = t.filter(|_| p.compound_path.is_empty());
    t.and_then(|t| still_plan(p, t).ok()).into_iter().collect()
}

fn still_plan(p: &Project, t: i64) -> Result<RenderPlan> {
    let mut plan = crate::render::flatten(p, t, t + 1)?;
    plan.audio.clear();
    plan.ducking.clear();
    plan.strips.clear();
    plan.buses.clear();
    Ok(plan)
}

pub fn auto_color_looks(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
    use_legacy: bool,
) -> Vec<(RenderPlan, bool)> {
    let Request::GradeAutoColor {
        target,
        node,
        at,
        tool,
    } = request
    else {
        return Vec::new();
    };
    let of = target_of(p, target, playhead);
    let at = time_or_playhead(p, at.as_ref(), playhead);
    let legacy = !*tool && use_legacy;
    let plan = of.and_then(|of| auto_color_plan(p, &of, (node.unwrap_or(1), legacy), at?));
    plan.into_iter().map(|p| (p, legacy)).collect()
}

pub fn qualifier_pick_looks(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<RenderPlan> {
    let Request::GradeQualifierPick {
        target, node, at, ..
    } = request
    else {
        return Vec::new();
    };
    let of = target_of(p, target, playhead);
    let at = time_or_playhead(p, at.as_ref(), playhead);
    let plan = of.and_then(|of| pick_plan(p, &of, node.unwrap_or(1), at?));
    plan.into_iter().collect()
}

fn pick_plan(p: &Project, of: &ops::grade::GradeOf, n: u32, at: Option<i64>) -> Result<RenderPlan> {
    let reads = ("the picker", "grade.qualifier.pick");
    node_input_plan(p, of, (n, at, reads), |c, q| {
        if q.mode == crate::model::QualifierMode::Hsl {
            return Err(Error::invalid(format!(
                "node {n} has the HSL qualifier: the picker works in RGB, LUM and 3D"
            )));
        }
        *c = crate::model::Corrector::default();
        Ok(())
    })
}

fn auto_color_plan(
    p: &Project,
    of: &ops::grade::GradeOf,
    (n, legacy): (u32, bool),
    at: Option<i64>,
) -> Result<RenderPlan> {
    let reads = ("Auto Color", "grade.auto_color");
    node_input_plan(p, of, (n, at, reads), |c, _| {
        match legacy {
            false => *c = crate::model::Corrector::default(),
            true => {
                let usual = crate::model::Corrector::default();
                (c.lift, c.gain) = (usual.lift, usual.gain);
            }
        }
        Ok(())
    })
}

fn node_input_plan(
    p: &Project,
    of: &ops::grade::GradeOf,
    (n, at, (what, method)): (u32, Option<i64>, (&str, &str)),
    reset: impl FnOnce(&mut crate::model::Corrector, &crate::model::Qualifier) -> Result<()>,
) -> Result<RenderPlan> {
    let Some(id) = of.clip() else {
        return Err(Error::invalid(format!(
            "{what} works on the grade of a clip"
        )));
    };
    let t = at
        .ok_or_else(|| Error::usage(format!("{method} needs `at` (--at): there is no playhead")))?;
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: {what} reads a frame of the clip"
        )));
    }
    let frame = ops::grade::frame_of(p, of, t)?;
    let mut g = ops::grade::stored(p, of)?.at(frame as f64).into_owned();
    let d = g.node_mut(n).ok_or_else(|| ops::grade::no_node(n))?;
    if d.locked {
        return Err(ops::grade::locked(n));
    }
    let q = d.qualifier.clone();
    match &mut d.tool {
        crate::model::GradeTool::Corrector(c) => reset(c, &q)?,
        _ => return Err(Error::invalid(format!("node {n} is a mixer"))),
    }
    g.output = Some(crate::model::GradeLink::picture(n));
    g.alpha = None;
    solo_plan(p, of, (Some(frame), (t, t + 1)), g)
}

fn solo_plan(
    p: &Project,
    of: &ops::grade::GradeOf,
    (frame, (t0, t1)): (Option<i64>, (i64, i64)),
    g: crate::model::Grade,
) -> Result<RenderPlan> {
    use crate::model::Grade;
    use crate::request::GroupGrade;
    use ops::grade::GradeOf;
    let id = (of.clip()).ok_or_else(|| Error::invalid("the timeline grade has no clip to read"))?;
    let size = p.frame_size();
    let at = |w: &Grade| match frame {
        Some(f) => w.at(f as f64).into_owned(),
        None => w.clone(),
    };
    let own = ops::grade::whole(p, id)?.map(|w| at(&w));
    let group = ops::color_groups::of_clip(p, id).ok();
    let pre = group.and_then(|k| k.pre.as_ref()).map(at);
    let (pre, g) = match of {
        GradeOf::Clip(_, layer) => {
            let clip = (own.unwrap_or_else(|| Grade::usual(size))).below(*layer, g, size);
            (pre, Some(clip))
        }
        GradeOf::Group(_, GroupGrade::Pre) => (Some(g), None),
        GradeOf::Timeline => (None, Some(g)),
        GradeOf::Group(_, GroupGrade::Post) => (
            pre,
            ops::color_groups::around(None, own.as_ref(), Some(&g), size),
        ),
    };
    let first = matches!(of, GradeOf::Group(_, GroupGrade::Pre));
    solo_render(p, id, (pre, g, first), (t0, t1))
}

fn ungraded_plan(p: &Project, id: &str, frames: (i64, i64)) -> Result<RenderPlan> {
    solo_render(p, id, (None, None, true), frames)
}

fn solo_render(
    p: &Project,
    id: &str,
    (pre, g, first): (
        Option<crate::model::Grade>,
        Option<crate::model::Grade>,
        bool,
    ),
    (t0, t1): (i64, i64),
) -> Result<RenderPlan> {
    let mut solo = p.clone();
    solo.subtitles.clear();
    for track in &mut solo.tracks {
        track.clips.retain(|k| k.id == id);
        track.transitions.clear();
        track.video_enabled = true;
        for k in &mut track.clips {
            k.enabled = true;
            k.color_group = None;
        }
    }
    let picture = solo
        .tracks
        .iter_mut()
        .flat_map(|track| track.clips.iter_mut())
        .map(|k| k.picture.get_or_insert_with(Default::default))
        .next()
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    picture.opacity = None;
    picture.opacity_keys.clear();
    picture.composite_mode = None;
    picture.pre_clip_grade = pre;
    picture.grade = g;
    if first {
        picture.effects.clear();
    }
    let mut plan = crate::render::flatten(&solo, t0, t1)?;
    plan.timeline_grade = None;
    Ok(plan)
}

fn mask_plan(p: &Project, of: &ops::grade::GradeOf, n: u32, t: i64) -> Result<RenderPlan> {
    let ops::grade::GradeOf::Clip(id, _) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: the Magic Mask reads a frame of the clip"
        )));
    }
    let frame = ops::grade::frame_of(p, of, t)?;
    let mut g = ops::grade::stored(p, of)?.at(frame as f64).into_owned();
    let d = g.node_mut(n).ok_or_else(|| ops::grade::no_node(n))?;
    d.magic_mask = None;
    let input = (d.inputs.first().copied().flatten())
        .ok_or_else(|| Error::invalid(format!("nothing comes into node {n}")))?;
    g.output = Some(input);
    g.alpha = None;
    solo_plan(p, of, (Some(frame), (t, t + 1)), g)
}

fn upstream(
    g: &crate::model::Grade,
    from: Option<crate::model::GradeLink>,
) -> (
    Option<crate::model::GradeLink>,
    Vec<crate::model::GradeNode>,
) {
    let mut order: Vec<u32> = Vec::new();
    let mut queue: std::collections::VecDeque<u32> = from
        .map(|l| l.node)
        .filter(|v| *v > 0)
        .into_iter()
        .collect();
    while let Some(k) = queue.pop_front() {
        if order.contains(&k) {
            continue;
        }
        order.push(k);
        if let Some(d) = g.node(k) {
            let links = d.inputs.iter().flatten().chain(&d.key_from);
            queue.extend(links.map(|l| l.node).filter(|v| *v > 0));
        }
    }
    let renamed = |l: crate::model::GradeLink| crate::model::GradeLink {
        node: (order.iter().position(|v| *v == l.node)).map_or(0, |i| i as u32 + 1),
        made: 0,
        ..l
    };
    let nodes = (order.iter().filter_map(|k| g.node(*k)))
        .map(|d| {
            let mut d = d.clone();
            d.place = [0.0, 0.0];
            d.label = String::new();
            (d.animated, d.locked, d.auto_key, d.shared) = (false, false, false, None);
            for v in d.inputs.iter_mut().chain([&mut d.key_from]) {
                *v = v.map(renamed);
            }
            d
        })
        .collect();
    (from.map(renamed), nodes)
}

fn mask_input(p: &Project, of: &ops::grade::GradeOf, n: u32) -> Result<String> {
    let ops::grade::GradeOf::Clip(id, layer) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let g = ops::grade::stored(p, of)?;
    let d = g.node(n).ok_or_else(|| ops::grade::no_node(n))?;
    let (from, nodes) = upstream(&g, d.inputs.first().copied().flatten());
    let below = match *layer > 1 {
        true => ops::grade::whole(p, id)?.map(|mut w| {
            w.layers.truncate(layer - 2);
            w.kept_layers.clear();
            w
        }),
        false => None,
    };
    let mut picture = c.picture.as_deref().cloned().unwrap_or_default();
    picture.opacity = None;
    picture.opacity_keys.clear();
    picture.composite_mode = None;
    picture.grade = None;
    picture.pre_clip_grade = None;
    let mut clip = c.clone();
    (clip.id, clip.start, clip.enabled, clip.picture) = (String::new(), 0, true, None);
    (clip.name, clip.color, clip.color_group) = (None, None, None);
    (clip.link, clip.linked_at, clip.audio) = (None, None, None);
    (clip.render_cache, clip.versions) = (Default::default(), None);
    let media = p.media(&c.media).map(|m| {
        let mut m = media_seen(m);
        m.id = String::new();
        m
    });
    let s = &p.settings;
    let view = json!({
        "settings": [
            json!(s.fps),
            json!([s.width, s.height]),
            json!(s.timeline_colors),
            json!(s.scaling),
            json!(s.resize_filter),
            json!(s.retime),
            json!(s.upscaler),
            json!(s.input_lut),
        ],
        "media": media,
        "compound": compounds_seen(p, c),
        "clip": clip,
        "picture": picture,
        "group": ops::color_groups::of_clip(p, id).ok().and_then(|k| k.pre.as_ref()),
        "below": below,
        "input": from,
        "nodes": nodes,
    });
    Ok(crate::fingerprint::digest(
        &serde_json::to_vec(&view).unwrap_or_default(),
    ))
}

fn media_seen(m: &crate::model::Media) -> crate::model::Media {
    let mut m = m.clone();
    (m.name, m.bin, m.proxy) = (String::new(), String::new(), None);
    (m.marks, m.words, m.markers) = (Default::default(), Vec::new(), Vec::new());
    (m.color, m.camera, m.created) = (None, None, None);
    (m.scene, m.shot, m.take, m.comment) = (None, None, None, None);
    m.remote_versions = Vec::new();
    m
}

fn compounds_seen(p: &Project, c: &crate::model::Clip) -> Value {
    let mut found: Vec<&crate::model::Compound> = Vec::new();
    let mut media: Vec<crate::model::Media> = Vec::new();
    let mut groups: Vec<&crate::model::ColorGroup> = Vec::new();
    let mut next: Vec<&crate::model::Compound> = p.clip_compound(c).into_iter().collect();
    while let Some(k) = next.pop() {
        if found.iter().any(|f| f.id == k.id) {
            continue;
        }
        found.push(k);
        for x in p.compound_tracks(k).iter().flat_map(|t| &t.clips) {
            next.extend(p.clip_compound(x));
            if let Some(m) = p
                .media(&x.media)
                .filter(|m| !media.iter().any(|v| v.id == m.id))
            {
                media.push(media_seen(m));
            }
            if let Some(g) =
                ops::color_groups::acting(p, x).filter(|g| !groups.iter().any(|v| v.id == g.id))
            {
                groups.push(g);
            }
        }
    }
    let tracks: Vec<Value> = (found.iter())
        .map(|k| {
            let mut tracks = p.compound_tracks(k).to_vec();
            for c in tracks.iter_mut().flat_map(|t| &mut t.clips) {
                c.versions = None;
            }
            json!([k.fps, tracks])
        })
        .collect();
    let groups: Vec<Value> = (groups.iter())
        .map(|g| json!([g.id, g.pre, g.post]))
        .collect();
    json!({ "tracks": tracks, "media": media, "groups": groups })
}

fn mask_names(
    p: &Project,
    (of, n): (&ops::grade::GradeOf, u32),
    mask: &crate::model::MagicMask,
) -> Option<Vec<String>> {
    let input = mask_input(p, of, n).ok()?;
    let model = crate::masks::Size::of(mask.quality).model().id;
    let names = (mask.maps.iter()).map(|m| {
        let (seen, clicks) = match m.from {
            None => (format!("{input}\nframe {}", m.frame), m.frame),
            Some(f) => (format!("{input}\ntrack {f} {}", m.frame), f),
        };
        let points = ops::grade_masks::points(mask, clicks, m.subject);
        crate::masks::name(model, &seen, &points)
    });
    Some(names.collect())
}

fn graded(c: &crate::model::Clip) -> Option<&crate::model::Grade> {
    c.picture.as_ref().and_then(|v| v.grade.as_ref())
}

fn mask_count(tracks: &[crate::model::Track]) -> usize {
    let clips = tracks.iter().flat_map(|t| &t.clips);
    let nodes = clips.filter_map(graded).flat_map(|g| g.every_node());
    nodes.filter(|d| d.magic_mask.is_some()).count()
}

pub fn masked(p: &Project) -> bool {
    let sheets = std::iter::once(&p.tracks[..]).chain(p.compounds.iter().map(|k| &k.tracks[..]));
    sheets.map(mask_count).sum::<usize>() > 0
}

pub fn masks_refreshed(p: &mut Project) -> bool {
    if !masked(p) {
        return false;
    }
    let mut changed = false;
    for _ in 0..=p.compounds.len() {
        let mut renamed = sheet_refreshed(p);
        for id in played_compounds(p) {
            let mut inside = p.clone();
            if ops::compound::open_alone(&mut inside, &id).is_err() || !sheet_refreshed(&mut inside)
            {
                continue;
            }
            let fresh: Vec<&crate::model::Clip> =
                inside.tracks.iter().flat_map(|t| &t.clips).collect();
            if let Some(k) = p.compound_mut(&id) {
                for i in 0..k.tracks.len() {
                    for c in k.tracks[i].clips.iter_mut() {
                        if let Some(f) = fresh.iter().find(|f| f.id == c.id) {
                            c.picture = f.picture.clone();
                        }
                    }
                }
            }
            renamed = true;
        }
        if !renamed {
            break;
        }
        changed = true;
    }
    changed
}

fn sheet_refreshed(p: &mut Project) -> bool {
    let count = mask_count(&p.tracks);
    let mut failed: Vec<(ops::grade::GradeOf, u32)> = Vec::new();
    let mut renamed = false;
    for _ in 0..count * count + count {
        let Some((of, n, mut mask, names)) = stale_mask(p, &failed) else {
            break;
        };
        for (m, name) in mask.maps.iter_mut().zip(names) {
            m.name = name;
        }
        match ops::grade_masks::put(p, &of, n, mask) {
            Ok(()) => renamed = true,
            Err(_) => failed.push((of, n)),
        }
    }
    renamed
}

type StaleMask = (
    ops::grade::GradeOf,
    u32,
    crate::model::MagicMask,
    Vec<String>,
);

fn stale_mask(p: &Project, failed: &[(ops::grade::GradeOf, u32)]) -> Option<StaleMask> {
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        let Some(whole) = graded(c) else {
            continue;
        };
        for (i, g) in std::iter::once(whole).chain(&whole.layers).enumerate() {
            let of = ops::grade::GradeOf::Clip(c.id.clone(), i + 1);
            for (k, d) in g.nodes.iter().enumerate() {
                let n = k as u32 + 1;
                let Some(mask) = &d.magic_mask else {
                    continue;
                };
                if failed.iter().any(|(o, m)| *o == of && *m == n) {
                    continue;
                }
                let Some(names) = mask_names(p, (&of, n), mask) else {
                    continue;
                };
                if !(mask.maps.iter().map(|m| &m.name)).eq(&names) {
                    return Some((of, n, mask.clone(), names));
                }
            }
        }
    }
    None
}

pub fn masks_made_only(p: &mut Project) {
    let unmade = |d: &crate::model::GradeNode| {
        (d.magic_mask.as_ref()).is_some_and(|m| m.maps.iter().any(|v| !crate::masks::has(&v.name)))
    };
    ops::shared::each_node(p, unmade, |d| {
        if let Some(m) = &mut d.magic_mask {
            for v in m.maps.iter_mut().filter(|v| !crate::masks::has(&v.name)) {
                v.name = crate::masks::UNMADE.to_string();
            }
        }
    });
}

fn mask_track_plan(
    p: &Project,
    of: &ops::grade::GradeOf,
    n: u32,
    frames: (i64, i64),
) -> Result<RenderPlan> {
    let ops::grade::GradeOf::Clip(..) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let mut g = ops::grade::stored(p, of)?;
    let d = g.node_mut(n).ok_or_else(|| ops::grade::no_node(n))?;
    d.magic_mask = None;
    let input = (d.inputs.first().copied().flatten())
        .ok_or_else(|| Error::invalid(format!("nothing comes into node {n}")))?;
    g.output = Some(input);
    g.alpha = None;
    solo_plan(p, of, (None, frames), g)
}

#[derive(Debug, Clone)]
pub struct MaskNeed {
    pub plan: RenderPlan,
    pub size: crate::masks::Size,
    pub subjects: Vec<(String, Vec<crate::masks::Point>)>,
    pub download: bool,
}

struct MaskEdit {
    of: ops::grade::GradeOf,
    n: u32,
    mask: crate::model::MagicMask,
    needs: Vec<MaskNeed>,
    out: Value,
}

fn mask_edit(p: &Project, request: &Request, playhead: Option<i64>) -> Result<MaskEdit> {
    use ops::grade_masks::{ClickChange, click_changed, click_removed, clicked, mask_of};
    let opened = |target: &crate::request::GradeMaskTarget| {
        let of = target_of(p, target, playhead)?;
        let n = target.node.unwrap_or(1);
        let mask = mask_of(p, &of, n)?;
        Ok::<_, Error>((of, n, mask))
    };
    let (of, n, mut mask, touched, out, download) = match request {
        Request::GradeMaskClick {
            target,
            at,
            place,
            negative,
            subject,
            download,
        } => {
            let (of, n, mut mask) = opened(target)?;
            let t = time_or_playhead(p, at.as_ref(), playhead)?.ok_or_else(|| {
                Error::usage("grade.mask.click needs `at` (--at): there is no playhead")
            })?;
            let frame = ops::grade::frame_of(p, &of, t)?;
            let (s, click) = clicked(&mut mask, frame, (*place, *negative), *subject)?;
            let out = json!({ "subject": s, "click": click });
            (of, n, mask, vec![(frame, s)], out, *download)
        }
        Request::GradeMaskPaint {
            target,
            at,
            points,
            width,
            subtract,
        } => {
            let (of, n, mut mask) = opened(target)?;
            if mask.clicks.is_empty() {
                return Err(Error::invalid(format!(
                    "the Magic Mask of node {n} has no click: click first"
                )));
            }
            if points.is_empty() {
                return Err(Error::usage("a stroke needs at least one point"));
            }
            ops::grade_masks::stroked(points, *width)?;
            if mask.strokes.len() >= ops::grade_masks::MOST_STROKES {
                return Err(Error::invalid(format!(
                    "a Magic Mask takes {} strokes at most",
                    ops::grade_masks::MOST_STROKES
                )));
            }
            let t = time_or_playhead(p, at.as_ref(), playhead)?.ok_or_else(|| {
                Error::usage("grade.mask.paint needs `at` (--at): there is no playhead")
            })?;
            let frame = ops::grade::frame_of(p, &of, t)?;
            mask.strokes.push(crate::model::MaskStroke {
                frame,
                points: points.clone(),
                width: *width,
                subtract: *subtract,
            });
            let out = json!({ "stroke": mask.strokes.len() });
            (of, n, mask, Vec::new(), out, false)
        }
        Request::GradeMaskSet {
            target,
            reset,
            change: set,
            download,
        } => {
            let (of, n, mut mask) = opened(target)?;
            let change = ClickChange {
                on: set.on,
                place: set.place,
                negative: set.negative,
            };
            let finesse = ops::grade_masks::FinesseChange {
                mode: set.mode,
                shape: set.shape,
                radius: set.radius,
                iterations: set.iterations,
                blur_radius: set.blur_radius,
                in_out_ratio: set.in_out_ratio,
                black_clip: set.black_clip,
                white_clip: set.white_clip,
            };
            let settings =
                *reset || set.invert.is_some() || set.quality.is_some() || !finesse.is_empty();
            if settings && mask.clicks.is_empty() {
                return Err(Error::invalid(format!(
                    "the Magic Mask of node {n} has no click: click first"
                )));
            }
            if *reset {
                mask.finesse = crate::model::MaskFinesse::default();
                mask.current = None;
                mask.maps.clear();
            }
            if let Some(v) = set.invert {
                mask.invert = v;
            }
            mask.finesse = ops::grade_masks::finessed(mask.finesse, &finesse)?;
            let quality = set
                .quality
                .or(reset.then_some(crate::model::MaskQuality::Faster));
            let other = quality.filter(|q| *q != mask.quality);
            let mut touched = match set.click {
                Some(k) => vec![click_changed(&mut mask, k, &change)?],
                None if change != ClickChange::default() => {
                    return Err(Error::usage("`on`, `place` and `negative` need `click`"));
                }
                None if !settings => {
                    return Err(Error::usage(
                        "give `reset`, `invert`, `quality`, a Matte Finesse value or `click`",
                    ));
                }
                None => Vec::new(),
            };
            if let Some(q) = other {
                mask.quality = q;
                mask.current = None;
                mask.strokes.clear();
                if !*reset {
                    touched.extend(mask.clicks.iter().map(|c| (c.frame, c.subject)));
                    touched.sort_unstable();
                    touched.dedup();
                }
            }
            (of, n, mask, touched, Value::Null, *download)
        }
        Request::GradeMaskClear {
            target,
            click,
            at,
            from,
            to,
            download,
        } => {
            let (of, n, mut mask) = opened(target)?;
            let range = match (from, to) {
                (Some(a), Some(b)) => Some((a, b)),
                (None, None) => None,
                _ => return Err(Error::usage("give both `from` and `to`")),
            };
            let touched = match (click, at, range) {
                (Some(k), None, None) => vec![click_removed(&mut mask, *k)?],
                (None, None, Some((a, b))) => {
                    let (a, b) = (resolve(p, a, playhead)?, resolve(p, b, playhead)?);
                    let gone: Vec<usize> = (mask.clicks.iter().enumerate())
                        .filter(|(_, c)| {
                            ops::grade_masks::time_at(p, &of, c.frame)
                                .is_ok_and(|t| a <= t && t < b)
                        })
                        .map(|(i, _)| i + 1)
                        .collect();
                    if gone.is_empty() {
                        return Err(Error::not_found(format!(
                            "the Magic Mask of node {n} has no click from {a} up to {b}"
                        )));
                    }
                    let removed: Result<Vec<_>> = (gone.into_iter().rev())
                        .map(|k| click_removed(&mut mask, k))
                        .collect();
                    removed?
                }
                (None, Some(at), None) => {
                    let t = time_or_playhead(p, Some(at), playhead)?
                        .ok_or_else(|| Error::usage("grade.mask.clear needs a frame for `at`"))?;
                    let frame = ops::grade::frame_of(p, &of, t)?;
                    let gone: Vec<usize> = (mask.clicks.iter().enumerate())
                        .filter(|(_, c)| c.frame == frame)
                        .map(|(i, _)| i + 1)
                        .collect();
                    let strokes = mask.strokes.len();
                    mask.strokes.retain(|s| s.frame != frame);
                    if gone.is_empty() && mask.strokes.len() == strokes {
                        return Err(Error::not_found(format!(
                            "the Magic Mask of node {n} has no click or stroke on frame {frame}"
                        )));
                    }
                    let removed: Result<Vec<_>> = (gone.into_iter().rev())
                        .map(|k| click_removed(&mut mask, k))
                        .collect();
                    removed?
                }
                (None, None, None) => {
                    mask = ops::grade_masks::settings_of(&mask);
                    Vec::new()
                }
                _ => return Err(Error::usage("give one of `click`, `at` and `from`")),
            };
            (of, n, mask, touched, Value::Null, *download)
        }
        _ => return Err(Error::invalid("not a Magic Mask request")),
    };
    let needs = mask_maps(p, (&of, n), &mut mask, &touched, download)?;
    Ok(MaskEdit {
        of,
        n,
        mask,
        needs,
        out,
    })
}

fn mask_maps(
    p: &Project,
    (of, n): (&ops::grade::GradeOf, u32),
    mask: &mut crate::model::MagicMask,
    touched: &[(i64, u32)],
    download: bool,
) -> Result<Vec<MaskNeed>> {
    for &(f, _) in touched {
        mask.current = ops::grade_masks::outdated(mask.current, mask.reference, f);
    }
    let current = mask.current;
    mask.maps
        .retain(|m| m.from.is_none() || current.is_some_and(|[a, b]| (a..=b).contains(&m.frame)));
    click_maps(p, (of, n), mask, touched, download)
}

fn click_maps(
    p: &Project,
    (of, n): (&ops::grade::GradeOf, u32),
    mask: &mut crate::model::MagicMask,
    touched: &[(i64, u32)],
    download: bool,
) -> Result<Vec<MaskNeed>> {
    let size = crate::masks::Size::of(mask.quality);
    let mut frames: Vec<i64> = touched.iter().map(|v| v.0).collect();
    frames.sort_unstable();
    frames.dedup();
    let input = mask_input(p, of, n)?;
    let mut needs = Vec::new();
    for frame in frames {
        let Ok(t) = ops::grade_masks::time_at(p, of, frame) else {
            let gone: Vec<u32> = (touched.iter().filter(|v| v.0 == frame).map(|v| v.1)).collect();
            mask.maps
                .retain(|m| m.frame != frame || !gone.contains(&m.subject));
            continue;
        };
        let plan = mask_plan(p, of, n, t)?;
        let seen = format!("{input}\nframe {frame}");
        let mut subjects: Vec<(String, Vec<crate::masks::Point>)> = Vec::new();
        for &(_, s) in touched.iter().filter(|v| v.0 == frame) {
            mask.maps.retain(|m| m.frame != frame || m.subject != s);
            let points = ops::grade_masks::points(mask, frame, s);
            if points.is_empty() {
                continue;
            }
            let name = crate::masks::name(size.model().id, &seen, &points);
            if !crate::masks::has(&name) && !subjects.iter().any(|(v, _)| *v == name) {
                subjects.push((name.clone(), points));
            }
            mask.maps.push(crate::model::MaskMap {
                frame,
                subject: s,
                name,
                from: None,
            });
        }
        if !subjects.is_empty() {
            needs.push(MaskNeed {
                plan,
                size,
                subjects,
                download,
            });
        }
    }
    mask.maps.sort_by_key(|m| (m.frame, m.subject));
    Ok(needs)
}

#[derive(Debug, Clone)]
pub struct TrackNeed {
    pub plan: RenderPlan,
    pub size: crate::masks::Size,
    pub source: std::path::PathBuf,
    pub at: i64,
    pub clip: usize,
    pub backward: bool,
    pub forward: bool,
    pub subjects: Vec<Vec<crate::masks::Point>>,
    pub later: Vec<(i64, usize, Vec<crate::masks::Point>)>,
    pub names: Vec<(i64, usize, String)>,
    pub download: bool,
}

struct TrackEdit {
    of: ops::grade::GradeOf,
    n: u32,
    mask: crate::model::MagicMask,
    needs: Vec<MaskNeed>,
    need: Option<TrackNeed>,
    out: Value,
}

fn mask_track(p: &Project, request: &Request, playhead: Option<i64>) -> Result<TrackEdit> {
    let Request::GradeMaskTrack {
        target,
        way,
        length,
        download,
    } = request
    else {
        return Err(Error::invalid("not a grade.mask.track request"));
    };
    let of = target_of(p, target, playhead)?;
    let n = target.node.unwrap_or(1);
    let mut mask = ops::grade_masks::mask_of(p, &of, n)?;
    let size = crate::masks::Size::of(mask.quality);
    let frame = mask.reference.ok_or_else(|| {
        Error::invalid(format!(
            "the Magic Mask of node {n} has no click: click first"
        ))
    })?;
    let ops::grade::GradeOf::Clip(id, _) = &of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let t = ops::grade_masks::time_at(p, &of, frame).map_err(|_| {
        Error::invalid(format!(
            "{id} does not show frame {frame}, the reference frame of the Magic Mask"
        ))
    })?;
    let subjects = ops::grade_masks::clicked_subjects(&mask, frame);
    if subjects.is_empty() {
        return Err(Error::invalid(format!(
            "the Magic Mask of node {n} has no click on its reference frame {frame}: click there first"
        )));
    }
    let reach = length.map_or(i64::MAX, i64::from);
    let t0 = match way.backward() {
        true => t.saturating_sub(reach).max(c.start),
        false => t,
    };
    let t1 = match way.forward() {
        true => t.saturating_add(reach).min(c.end() - 1) + 1,
        false => t + 1,
    };
    let source = (p.media(&c.media).map(|m| m.path.clone())).unwrap_or_default();
    let plan = mask_track_plan(p, &of, n, (t0, t1))?;
    let input = mask_input(p, &of, n)?;
    let mut seen = std::collections::BTreeSet::from([frame]);
    let mut reached = Vec::new();
    for u in (t + 1..t1).chain((t0..t).rev()) {
        let f = ops::grade::frame_of(p, &of, u)?;
        if seen.insert(f) {
            reached.push((u - t0, f));
        }
    }
    let clicked: Vec<Vec<crate::masks::Point>> = (subjects.iter())
        .map(|s| ops::grade_masks::points(&mask, frame, *s))
        .collect();
    let mut bare: Vec<(i64, u32)> = (std::iter::once(frame).chain(reached.iter().map(|v| v.1)))
        .flat_map(|f| {
            ops::grade_masks::clicked_subjects(&mask, f)
                .into_iter()
                .map(move |s| (f, s))
        })
        .filter(|(f, s)| !(mask.maps.iter()).any(|m| m.frame == *f && m.subject == *s))
        .collect();
    bare.sort_unstable();
    bare.dedup();
    let needs = click_maps(p, (&of, n), &mut mask, &bare, *download)?;
    let mut names = Vec::new();
    let mut made = Vec::new();
    let mut later = Vec::new();
    for &(i, f) in &reached {
        for (k, &s) in subjects.iter().enumerate() {
            let points = ops::grade_masks::points(&mask, f, s);
            let stays = !points.is_empty();
            if stays {
                later.push((i, k, points));
            }
            if stays && crate::masks::RULES.clicked_stays {
                continue;
            }
            let start = ops::grade_masks::track_start(&mask, frame, f, s);
            let looked = format!("{input}\ntrack {start} {f}");
            let carried = ops::grade_masks::points(&mask, start, s);
            let name = crate::masks::name(size.model().id, &looked, &carried);
            names.push((i, k, name.clone()));
            made.push(crate::model::MaskMap {
                frame: f,
                subject: s,
                name,
                from: Some(start),
            });
        }
    }
    let over: std::collections::BTreeSet<(i64, u32)> =
        made.iter().map(|m| (m.frame, m.subject)).collect();
    mask.maps.retain(|m| !over.contains(&(m.frame, m.subject)));
    let count = made.len();
    mask.maps.extend(made);
    mask.maps.sort_by_key(|m| (m.frame, m.subject));
    let ends = reached.iter().map(|v| v.1).chain([frame]);
    let (first, last) = (
        ends.clone().min().unwrap_or(frame),
        ends.max().unwrap_or(frame),
    );
    let joined =
        |v: Option<[i64; 2]>| Some(v.map_or([first, last], |[a, b]| [a.min(first), b.max(last)]));
    mask.tracked = joined(mask.tracked);
    mask.current = joined(mask.current);
    let out = json!({
        "subjects": subjects,
        "first": first,
        "last": last,
        "maps": count,
    });
    let need = (!names.is_empty()).then(|| TrackNeed {
        plan,
        size,
        source,
        at: t - t0,
        clip: usize::try_from(c.duration).unwrap_or(0),
        backward: way.backward(),
        forward: way.forward(),
        subjects: clicked,
        later,
        names,
        download: *download,
    });
    Ok(TrackEdit {
        of,
        n,
        mask,
        needs,
        need,
        out,
    })
}

fn mask_retrack(p: &mut Project, download: bool) -> Result<(usize, Vec<TrackNeed>)> {
    let mut found = Vec::new();
    for c in p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.enabled) {
        let Some(whole) = graded(c) else {
            continue;
        };
        for (i, g) in std::iter::once(whole).chain(&whole.layers).enumerate() {
            for (k, d) in g.nodes.iter().enumerate() {
                let stale = (d.magic_mask.as_ref()).is_some_and(|m| m.stale().next().is_some());
                if stale {
                    found.push((c.id.clone(), i + 1, k as u32 + 1));
                }
            }
        }
    }
    let mut frames = 0;
    let mut needs = Vec::new();
    for (id, layer, node) in found {
        let of = ops::grade::GradeOf::Clip(id.clone(), layer);
        let Ok(mask) = ops::grade_masks::mask_of(p, &of, node) else {
            continue;
        };
        let Some(r) = mask.reference else {
            continue;
        };
        let before = mask.stale().count();
        let ways = [
            (
                crate::model::TrackWay::Forward,
                mask.stale().filter(|f| *f >= r).max().map(|f| f - r),
            ),
            (
                crate::model::TrackWay::Backward,
                mask.stale().filter(|f| *f < r).min().map(|f| r - f),
            ),
        ];
        for (way, length) in ways {
            let Some(length) = length.and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let request = Request::GradeMaskTrack {
                target: crate::request::GradeMaskTarget {
                    clip: Some(id.clone()),
                    layer: Some(layer),
                    node: Some(node),
                },
                way,
                length: Some(length),
                download,
            };
            let Ok(edit) = mask_track(p, &request, None) else {
                continue;
            };
            needs.extend(edit.need);
            ops::grade_masks::put(p, &edit.of, edit.n, edit.mask)?;
        }
        let after = ops::grade_masks::mask_of(p, &of, node).map_or(before, |m| m.stale().count());
        frames += before.saturating_sub(after);
    }
    Ok((frames, needs))
}

pub fn mask_retrack_looks(p: &Project, download: bool) -> (usize, Vec<TrackNeed>) {
    mask_retrack(&mut p.clone(), download).unwrap_or_default()
}

pub fn mask_tracked(env: &dyn Env, need: &TrackNeed) -> Result<()> {
    if need
        .names
        .iter()
        .all(|(_, _, name)| crate::masks::has(name))
    {
        return Ok(());
    }
    env.subject_tracks(need, &mut |f, maps| {
        for (_, k, name) in need.names.iter().filter(|v| v.0 == f) {
            if let Some(map) = maps.get(*k) {
                crate::masks::put(name, map.clone());
            }
        }
        Ok(())
    })
}

pub fn mask_track_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<TrackNeed> {
    mask_track(p, request, playhead)
        .ok()
        .and_then(|e| e.need)
        .into_iter()
        .collect()
}

pub fn mask_made(env: &dyn Env, need: &MaskNeed) -> Result<()> {
    let points: Vec<Vec<crate::masks::Point>> =
        need.subjects.iter().map(|(_, p)| p.clone()).collect();
    let maps = env.subject_masks(&need.plan, need.size, &points, need.download)?;
    for ((name, _), map) in need.subjects.iter().zip(maps) {
        crate::masks::put(name, map);
    }
    Ok(())
}

fn played_compounds(p: &Project) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut sheets: Vec<&[crate::model::Track]> = vec![&p.tracks];
    while let Some(tracks) = sheets.pop() {
        let clips = tracks.iter().flat_map(|t| &t.clips).filter(|c| c.enabled);
        for k in clips.filter_map(|c| p.clip_compound(c)) {
            if !found.contains(&k.id) {
                found.push(k.id.clone());
                sheets.push(p.compound_tracks(k));
            }
        }
    }
    found
}

pub fn mask_remakes(p: &Project, download: bool) -> (Vec<MaskNeed>, Vec<TrackNeed>) {
    let mut needs = sheet_remakes(p, download);
    for id in played_compounds(p) {
        let mut inside = p.clone();
        if ops::compound::open_alone(&mut inside, &id).is_ok() {
            let (clicks, tracks) = sheet_remakes(&inside, download);
            needs.0.extend(clicks);
            needs.1.extend(tracks);
        }
    }
    needs
}

fn track_remake(
    p: &Project,
    (of, n): (&ops::grade::GradeOf, u32),
    mask: &crate::model::MagicMask,
    (from, download): (i64, bool),
) -> Option<TrackNeed> {
    let ops::grade::GradeOf::Clip(id, _) = of else {
        return None;
    };
    let ours: Vec<&crate::model::MaskMap> =
        (mask.maps.iter().filter(|m| m.from == Some(from))).collect();
    let missing: Vec<&crate::model::MaskMap> = (ours.iter().copied())
        .filter(|m| !crate::masks::has(&m.name))
        .collect();
    if !(missing.iter()).any(|m| ops::grade_masks::time_at(p, of, m.frame).is_ok()) {
        return None;
    }
    let whole = p.clip(id)?.duration;
    let lo = ours.iter().map(|m| m.frame).chain([from]).min()?;
    let hi = ours.iter().map(|m| m.frame).chain([from]).max()?;
    let wide = widened(p, id, (lo, hi))?;
    let c = wide.clip(id)?;
    let plan = mask_track_plan(&wide, of, n, (c.start, c.end())).ok()?;
    let subjects = ops::grade_masks::clicked_subjects(mask, from);
    let clicked: Vec<Vec<crate::masks::Point>> = (subjects.iter())
        .map(|s| ops::grade_masks::points(mask, from, *s))
        .collect();
    let names: Vec<(i64, usize, String)> = (missing.iter())
        .filter_map(|m| {
            let k = subjects.iter().position(|s| *s == m.subject)?;
            Some((m.frame - lo, k, m.name.clone()))
        })
        .collect();
    let mut later = Vec::new();
    for g in (lo..=hi).filter(|g| *g != from) {
        for (k, &s) in subjects.iter().enumerate() {
            let points = ops::grade_masks::points(mask, g, s);
            if !points.is_empty() {
                later.push((g - lo, k, points));
            }
        }
    }
    let source = (p.media(&c.media).map(|m| m.path.clone())).unwrap_or_default();
    Some(TrackNeed {
        plan,
        size: crate::masks::Size::of(mask.quality),
        source,
        at: from - lo,
        clip: usize::try_from(whole).unwrap_or(0),
        backward: lo < from,
        forward: from < hi,
        subjects: clicked,
        later,
        names,
        download,
    })
}

fn widened(p: &Project, id: &str, (lo, hi): (i64, i64)) -> Option<Project> {
    let mut wide = p.clone();
    let c = (wide.tracks.iter_mut())
        .flat_map(|t| t.clips.iter_mut())
        .find(|c| c.id == id)?;
    c.walk(lo - c.content_at(c.start));
    c.duration = hi - lo + 1;
    Some(wide)
}

fn sheet_remakes(p: &Project, download: bool) -> (Vec<MaskNeed>, Vec<TrackNeed>) {
    let mut needs = Vec::new();
    let mut tracks = Vec::new();
    let clips = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.enabled);
    for c in clips {
        let Some(whole) = c.picture.as_ref().and_then(|v| v.grade.as_ref()) else {
            continue;
        };
        let layers = std::iter::once(whole).chain(&whole.layers);
        for (i, g) in layers.enumerate() {
            let of = ops::grade::GradeOf::Clip(c.id.clone(), i + 1);
            for (k, d) in g.nodes.iter().enumerate() {
                let Some(stored) = &d.magic_mask else {
                    continue;
                };
                let on = (&of, k as u32 + 1);
                let names = mask_names(p, on, stored).unwrap_or_default();
                let mut mask = stored.clone();
                mask.maps = (mask.maps.into_iter().zip(names))
                    .filter(|(m, v)| m.name == *v)
                    .map(|(m, _)| m)
                    .collect();
                let mask = &mask;
                let mut froms: Vec<i64> = (mask.maps.iter())
                    .filter(|m| !crate::masks::has(&m.name))
                    .filter_map(|m| m.from)
                    .collect();
                froms.sort_unstable();
                froms.dedup();
                let remade = froms
                    .into_iter()
                    .filter_map(|f| track_remake(p, on, mask, (f, download)));
                tracks.extend(remade);
                let missing: Vec<&crate::model::MaskMap> = (mask.maps.iter())
                    .filter(|m| m.from.is_none() && !crate::masks::has(&m.name))
                    .collect();
                let mut frames: Vec<i64> = missing.iter().map(|m| m.frame).collect();
                frames.sort_unstable();
                frames.dedup();
                for frame in frames {
                    let Ok(t) = ops::grade_masks::time_at(p, &of, frame) else {
                        continue;
                    };
                    let Ok(plan) = mask_plan(p, &of, k as u32 + 1, t) else {
                        continue;
                    };
                    let mut subjects: Vec<(String, Vec<crate::masks::Point>)> = Vec::new();
                    for m in missing.iter().filter(|m| m.frame == frame) {
                        let points = ops::grade_masks::points(mask, frame, m.subject);
                        if !points.is_empty() && !subjects.iter().any(|(v, _)| *v == m.name) {
                            subjects.push((m.name.clone(), points));
                        }
                    }
                    if !subjects.is_empty() {
                        needs.push(MaskNeed {
                            plan,
                            size: crate::masks::Size::of(mask.quality),
                            subjects,
                            download,
                        });
                    }
                }
            }
        }
    }
    (needs, tracks)
}

pub fn mask_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<MaskNeed> {
    mask_edit(p, request, playhead).map_or_else(|_| Vec::new(), |e| e.needs)
}

pub fn track_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<TrackLook> {
    let Request::MotionTrack {
        clip,
        node,
        pattern,
        frame,
        way,
        length,
        download,
    } = request
    else {
        return Vec::new();
    };
    let id = resolve_clip(p, clip, playhead).ok();
    let on = (node.as_str(), pattern.unwrap_or(1), *frame);
    let start = id.and_then(|id| track_start(p, &id, on, playhead, (*way, *length)).ok());
    start
        .map(|(media, _, plan, follow)| (media, plan, follow, *download))
        .into_iter()
        .collect()
}

struct FindPlan {
    id: String,
    media: Media,
    subject: Subject,
    rules: crate::motion::Join,
    frames: (i64, i64),
    rate: f64,
    look: Look,
}

fn find_plan(p: &Project, request: &Request, playhead: Option<i64>) -> Result<FindPlan> {
    let Request::MotionFind {
        clip,
        node,
        subject,
        model,
        replace,
        size,
        start,
        keep,
        overlap,
        wait,
        shortest,
        steady,
        ..
    } = request
    else {
        return Err(Error::invalid("not a motion.find request"));
    };
    let asked = crate::model::FindValues {
        subject: *subject,
        model: *model,
        size: *size,
        start: *start,
        keep: *keep,
        overlap: *overlap,
        wait: *wait,
        shortest: *shortest,
        steady: *steady,
    };
    let id = resolve_clip(p, clip, playhead)?;
    let kept = ops::motion::find_values(p, &id, node).unwrap_or_default();
    let values = asked.over(kept);
    let subject = values.subject.unwrap_or_default();
    let rules = crate::motion::Join::of(subject).with(&values);
    if let Some(why) = rules.problem() {
        return Err(Error::usage(why));
    }
    let model = match model {
        Some(m) => *m,
        None => kept.model.unwrap_or_default().for_subject(subject),
    };
    finder_checked(model, subject, values.size)?;
    ops::motion::findable(p, &id, node, subject, *replace)?;
    let c = p.clip(&id);
    let media = c.and_then(|c| Some((p.media(&c.media).cloned()?, c)));
    let (media, c) = media.ok_or_else(|| Error::not_found(format!("{id} has no media")))?;
    let (frames, rate) = ops::motion::file_frames(p, c);
    let look = Look {
        side: values.size,
        model,
        ..subject_look(&media, rate, frames)
    };
    Ok(FindPlan {
        id,
        media,
        subject,
        rules,
        frames,
        rate,
        look,
    })
}

pub fn subject_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<SubjectLook> {
    let Request::MotionFind { download, .. } = request else {
        return Vec::new();
    };
    let plan = find_plan(p, request, playhead).ok();
    plan.map(|f| (f.media, f.subject, f.look, *download))
        .into_iter()
        .collect()
}

pub fn smart_switch_looks(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> ops::smart_switch::SmartSwitchLooks {
    let Request::MulticamSmartSwitch {
        clips,
        at,
        min_duration,
        delay,
        auto_wide,
        wide_angle,
        wide_frequency,
        wide_intro_outro,
        wide_silence,
        switch,
        quality,
        audio_only,
        download,
    } = request
    else {
        return Default::default();
    };
    let ids = if clips.is_empty() {
        Vec::new()
    } else {
        match resolve_clips(p, clips, playhead) {
            Ok(v) => v,
            Err(_) => return Default::default(),
        }
    };
    let at = if ids.is_empty() {
        speed_at(p, at.as_ref(), playhead, "multicam.smart_switch").ok()
    } else {
        None
    };
    let settings = ops::smart_switch::SmartSwitchSettings {
        min_duration: *min_duration,
        delay: *delay,
        auto_wide: *auto_wide,
        wide_angle: wide_angle.clone(),
        wide_frequency: *wide_frequency,
        wide_intro_outro: *wide_intro_outro,
        wide_silence: *wide_silence,
        switch: *switch,
        quality: *quality,
        audio_only: *audio_only,
        download: *download,
    };
    ops::smart_switch::looks(p, &ids, at, &settings)
}

pub fn find_subject(p: &Project, request: &Request, playhead: Option<i64>) -> Option<Subject> {
    find_plan(p, request, playhead).ok().map(|f| f.subject)
}

struct StabilizePlan {
    id: String,
    media: Vec<Media>,
    plan: RenderPlan,
    look: crate::analysis::Shaky,
    stabilization: crate::model::Stabilization,
    shot: crate::stabilize::Shot,
}

fn stabilize_plan(p: &Project, request: &Request, playhead: Option<i64>) -> Result<StabilizePlan> {
    let Request::PictureStabilize {
        clip,
        mode,
        camera_lock,
        zoom,
        cropping_ratio,
        smooth,
        strength,
    } = request
    else {
        return Err(Error::invalid("not a picture.stabilize request"));
    };
    let id = resolve_clip(p, clip, playhead)?;
    let set = crate::request::StabilizationSet {
        mode: *mode,
        camera_lock: *camera_lock,
        zoom: *zoom,
        cropping_ratio: *cropping_ratio,
        smooth: *smooth,
        strength: *strength,
        on: None,
    };
    let (media, stabilization) = ops::picture::stabilizable(p, &id, &set)?;
    let c = p
        .clip(&id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let frames = crate::composition::Frames::of(p, c);
    let plan = crate::render::own_picture(p, &id)?;
    let look = crate::analysis::Shaky {
        mode: stabilization.values.mode,
        frames: (
            frames.mark_in - frames.first,
            frames.mark_out - frames.first + 1,
        ),
    };
    let shot = crate::stabilize::Shot {
        first: frames.zero + frames.mark_in,
        fps: plan.fps.as_f64(),
        height: f64::from(plan.height),
    };
    Ok(StabilizePlan {
        id,
        media,
        plan,
        look,
        stabilization,
        shot,
    })
}

pub type StabilizeLook = (Vec<Media>, RenderPlan, crate::analysis::Shaky);

struct LensPlan {
    id: String,
    media: Vec<Media>,
    plan: RenderPlan,
    frame: i64,
    at: Option<i64>,
}

fn lens_plans(p: &Project, request: &Request, playhead: Option<i64>) -> Result<Vec<LensPlan>> {
    let Request::PictureAnalyzeLens { clips, at } = request else {
        return Err(Error::invalid("not a picture.analyze_lens request"));
    };
    let ids = resolve_clips(p, &clips.to_vec(), playhead)?;
    let at = time_or_playhead(p, at.as_ref(), playhead)?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let media = ops::picture::lens_analyzable(p, &id)?;
        let c = p
            .clip(&id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let frames = crate::composition::Frames::of(p, c);
        let plan = crate::render::lens_source(p, &id)?;
        let max_frame = (frames.last - frames.first).max(0);
        let effective_at = at
            .filter(|&t| t >= c.start && t < c.end())
            .unwrap_or_else(|| c.start + (c.duration - 1).max(0) / 2);
        let target = frames.clock.frame(c.content_at(effective_at)) - frames.zero;
        let frame = (target - frames.first).clamp(0, max_frame);
        out.push(LensPlan {
            id,
            media,
            plan,
            frame,
            at: Some(effective_at),
        });
    }
    Ok(out)
}

pub type LensLook = (Vec<Media>, RenderPlan, i64);

pub fn lens_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<LensLook> {
    lens_plans(p, request, playhead)
        .unwrap_or_default()
        .into_iter()
        .map(|l| (l.media, l.plan, l.frame))
        .collect()
}

struct WindowRun {
    of: ops::grade::GradeOf,
    n: u32,
    i: usize,
    start: i64,
    media: Vec<Media>,
    plan: RenderPlan,
    look: crate::analysis::WindowLook,
}

fn window_run(p: &Project, request: &Request, playhead: Option<i64>) -> Result<WindowRun> {
    let Request::GradeWindowTrackRun {
        clip,
        layer,
        node,
        window,
        at,
        way,
        length,
        finds,
    } = request
    else {
        return Err(Error::invalid("not a grade.window.track.run request"));
    };
    let finds = (finds.clone()).unwrap_or_else(|| crate::model::WindowFind::ALL.to_vec());
    if finds.is_empty() {
        return Err(Error::usage(
            "give at least one move in `finds`: pan, tilt, zoom, rotate or perspective",
        ));
    }
    let of = grade_of(p, clip, (false, *layer, None), playhead)?;
    let ops::grade::GradeOf::Clip(id, _) = &of else {
        return Err(Error::invalid("the tracker works on the grade of a clip"));
    };
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let t = time_or_playhead(p, at.as_ref(), playhead)?
        .ok_or_else(|| Error::usage("give `at`, the frame where the run starts"))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: the run starts on a frame of the clip"
        )));
    }
    let g = ops::grade::stored(p, &of)?;
    let d = g.node(*node).ok_or_else(|| ops::grade::no_node(*node))?;
    if d.locked {
        return Err(ops::grade::locked(*node));
    }
    let w = d.windows.get(*window).ok_or_else(|| {
        Error::not_found(format!(
            "node {node} has {} windows: there is no window {window}",
            d.windows.len()
        ))
    })?;
    if matches!(w.shape, crate::model::WindowShape::Gradient { .. }) {
        return Err(Error::invalid("a gradient window takes no track"));
    }
    let reach = length.map_or(i64::MAX, i64::from);
    let t0 = match way.backward() {
        true => t.saturating_sub(reach).max(c.start),
        false => t,
    };
    let t1 = match way.forward() {
        true => t.saturating_add(reach).min(c.end() - 1) + 1,
        false => t + 1,
    };
    if t1 - t0 < 2 {
        return Err(Error::invalid(format!(
            "the run from frame {t} reaches no other frame of {id}"
        )));
    }
    let start = ops::grade::frame_of(p, &of, t)?;
    let shown = crate::model::GradeWindow {
        track: w.track.as_ref().and_then(|k| k.held(start)),
        ..w.placed_at(start as f64).bounded()
    };
    let region = crate::window_key::region(&shown, p.frame_size());
    if region.len() < 3 {
        return Err(Error::invalid(format!(
            "window {window} of node {node} has no area to track"
        )));
    }
    let plan = ungraded_plan(p, id, (t0, t1))?;
    let media = p.media(&c.media).cloned().into_iter().collect();
    let look = crate::analysis::WindowLook {
        at: t - t0,
        frames: (0, t1 - t0),
        way: *way,
        finds,
        region,
        middle: crate::window_key::middle(&shown, p.frame_size()),
    };
    Ok(WindowRun {
        of,
        n: *node,
        i: *window,
        start: t0,
        media,
        plan,
        look,
    })
}

pub type WindowTrackLook = (Vec<Media>, RenderPlan, crate::analysis::WindowLook);

pub fn window_track_looks(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<WindowTrackLook> {
    let run = window_run(p, request, playhead).ok();
    run.map(|r| (r.media, r.plan, r.look)).into_iter().collect()
}

fn window_tracked(
    p: &mut Project,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
) -> Result<Value> {
    let run = window_run(p, request, playhead)?;
    let flow = env.window_flow(&run.media, &run.plan, run.look.clone())?;
    let size = p.frame_size();
    let at = run.start + run.look.at;
    let first = ops::grade::frame_of(p, &run.of, at)?;
    let g = ops::grade::stored(p, &run.of)?;
    let held = (g.node(run.n).and_then(|d| d.windows.get(run.i)))
        .and_then(|w| w.track.as_ref())
        .and_then(|k| k.at(first))
        .unwrap_or(crate::stabilize::SAME);
    let ahead = (run.look.at..flow.first + flow.matrices.len() as i64).map(|k| k - flow.first);
    let behind = (flow.first..run.look.at).rev().map(|k| k - flow.first);
    let mut put: Vec<(i64, [f64; 9])> = Vec::new();
    for k in ahead.chain(behind) {
        let Some(m) = flow.matrices.get(k as usize) else {
            continue;
        };
        let f = ops::grade::frame_of(p, &run.of, run.start + flow.first + k)?;
        if put.iter().any(|v| v.0 == f) {
            continue;
        }
        let moved = crate::window_key::on_middle(m, size);
        put.push((f, crate::stabilize::times(&moved, &held)));
    }
    let [lo, hi] = ops::grade_windows::track_run(p, &run.of, (run.n, run.i), (first, &put))?;
    Ok(json!({ "first": lo, "last": hi, "whole": flow.whole }))
}

pub fn stabilize_looks(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<StabilizeLook> {
    let plan = stabilize_plan(p, request, playhead).ok();
    plan.map(|s| (s.media, s.plan, s.look))
        .into_iter()
        .collect()
}

enum Follows {
    Subject {
        subject: Option<Subject>,
        look: Look,
        span: (i64, i64),
        rate: f64,
    },
    Reference {
        plan: Box<RenderPlan>,
        follow: crate::analysis::Follow,
        base: i64,
    },
}

struct ReframePlan {
    id: String,
    media: Media,
    follows: Follows,
    files: Vec<i64>,
    frames: Vec<crate::reframe::Frame>,
    shape: crate::reframe::Shape,
    rules: crate::reframe::Rules,
    download: bool,
}

fn finder_checked(
    model: crate::model::FindModel,
    subject: Subject,
    size: Option<u32>,
) -> Result<()> {
    if !model.finds(subject) {
        return Err(Error::usage(format!(
            "the {} model (--model) finds only faces",
            model.name()
        )));
    }
    let sides = crate::analysis::SIDES;
    if size.is_some_and(|s| !(sides.0..=sides.1).contains(&s)) {
        return Err(Error::usage(format!(
            "size (--size) is from {} to {} pixels",
            sides.0, sides.1
        )));
    }
    Ok(())
}

fn reframe_rules(request: &Request) -> Result<crate::reframe::Rules> {
    let Request::PictureReframe {
        mode,
        smooth,
        tolerance,
        ..
    } = request
    else {
        return Err(Error::invalid("not a picture.reframe request"));
    };
    let (sl, sh) = crate::reframe::SMOOTH;
    let smooth = smooth.unwrap_or(crate::reframe::USUAL_SMOOTH);
    if !(sl..=sh).contains(&smooth) {
        return Err(Error::usage(format!(
            "smooth (--smooth) is from {sl} to {sh} seconds"
        )));
    }
    let (tl, th) = crate::reframe::TOLERANCE;
    let tolerance = tolerance.unwrap_or(crate::reframe::USUAL_TOLERANCE);
    if !(tl..=th).contains(&tolerance) {
        return Err(Error::usage(format!(
            "tolerance (--tolerance) is from {tl} to {th} pixels"
        )));
    }
    Ok(crate::reframe::Rules {
        mode: *mode,
        smooth,
        tolerance,
    })
}

fn reframe_frames(p: &Project, c: &Clip) -> (Vec<i64>, Vec<crate::reframe::Frame>) {
    let f = crate::composition::Frames::of(p, c);
    let (fps, pace) = (p.fps().as_f64(), c.pace());
    let picture = c.picture.clone().unwrap_or_default();
    let mut files = Vec::new();
    let mut frames = Vec::new();
    let whole = crate::model::ZoomBox {
        center: crate::model::Picture::MIDDLE,
        size: 1.0,
    };
    let file = |t: i64| f.file(f.at(t)) as f64;
    let source = |t: i64| (c.source_in as f64 + c.phase + pace.exact(t - c.start)) / fps;
    let (first, last) = (c.start, c.end() - 1);
    let (file_from, file_to) = (file(first), file(last));
    let (source_from, source_to) = (source(first), source(last));
    let span = (last - first).max(1) as f64;
    for t in c.start..c.end() {
        let key = c.key_at(t as f64).round() as i64;
        let at = key as f64;
        let share = (t - c.start) as f64 / c.duration.max(1) as f64;
        let even = (t - first) as f64 / span;
        files.push((file_from + (file_to - file_from) * even).round() as i64);
        frames.push(crate::reframe::Frame {
            key,
            source: source_from + (source_to - source_from) * even,
            seen: None,
            cut: false,
            zoom: picture.scale_at(at),
            anchor: picture.pivot_at(at),
            turn: picture.turn_at(at).to_radians(),
            zoomed: picture.dynamic_zoom.map_or(whole, |z| z.at(share)),
            now: picture.place_at(at),
        });
    }
    (files, frames)
}

fn reframe_shape(p: &Project, c: &Clip, media: &Media) -> crate::reframe::Shape {
    let (w, h) = (p.width(), p.height());
    let picture = c.picture.clone().unwrap_or_default();
    let size = media.info.video.as_ref().map_or([1.0; 2], |v| {
        let scaling = picture.scaling.or(p.scaling());
        let sar = (v.sar[0], v.sar[1]);
        let [_, _, mw, mh] =
            crate::place::mapped(scaling, (v.width, v.height), sar, v.rotation, (w, h));
        [mw / f64::from(w), mh / f64::from(h)]
    });
    crate::reframe::Shape {
        size,
        flip: [picture.flip_horizontal, picture.flip_vertical],
        pixels: [f64::from(w), f64::from(h)],
        fps: p.fps().as_f64(),
    }
}

fn reframe_reference(
    p: &Project,
    c: &Clip,
    (shape, frames): (&crate::reframe::Shape, &[crate::reframe::Frame]),
    area: &crate::request::ReframeBox,
    at: i64,
) -> Result<Follows> {
    let inside = |v: f64| v.is_finite() && v > 0.0 && v <= 1.0;
    if !area.center.iter().all(|v| v.is_finite()) || !area.size.iter().all(|&v| inside(v)) {
        return Err(Error::usage(
            "the reference box (--reference) has a center and a size above 0 and at most 1",
        ));
    }
    if at < c.start || at >= c.end() {
        return Err(Error::invalid(format!(
            "{} is not at frame {at}: the reference box is on a frame of the clip",
            c.id
        )));
    }
    let frame = frames[(at - c.start) as usize];
    let seen = crate::reframe::Seen {
        center: area.center,
        size: area.size,
    };
    let picked = shape.picked(&frame, seen);
    let f = crate::composition::Frames::of(p, c);
    let base = f.file(f.first);
    let follow = crate::analysis::Follow {
        at: f.file(f.at(at)) - base,
        frames: (f.file(f.mark_in) - base, f.file(f.mark_out) + 1 - base),
        area: [
            picked.center[0],
            picked.center[1],
            picked.size[0],
            picked.size[1],
        ]
        .map(|v| v as f32),
        backward: true,
        forward: true,
        point: None,
        from: None,
    };
    let plan = Box::new(crate::render::own_picture(p, &c.id)?);
    Ok(Follows::Reference { plan, follow, base })
}

fn reframe_plans(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> Result<Vec<ReframePlan>> {
    let Request::PictureReframe {
        clips,
        reference,
        at,
        subject,
        model,
        size,
        download,
        ..
    } = request
    else {
        return Err(Error::invalid("not a picture.reframe request"));
    };
    let rules = reframe_rules(request)?;
    if reference.is_some() && subject.is_some() {
        return Err(Error::usage(
            "give a reference box (--reference) or a subject (--subject), not both",
        ));
    }
    if at.is_some() && reference.is_none() {
        return Err(Error::usage(
            "a frame (--at) goes with a reference box (--reference)",
        ));
    }
    match subject {
        Some(subject) => finder_checked(*model, *subject, *size)?,
        None if size.is_some() || *model != crate::model::FindModel::Fast => {
            return Err(Error::usage(
                "model (--model) and size (--size) go with a subject (--subject)",
            ));
        }
        None => {}
    }
    let mut ids = resolve_clips(p, &clips.to_vec(), playhead)?;
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    if reference.is_some() && ids.len() != 1 {
        return Err(Error::usage(
            "a reference box (--reference) frames one clip",
        ));
    }
    let mut out = Vec::new();
    for id in ids {
        let media = ops::picture::reframable(p, &id)?;
        let c = p
            .clip(&id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let (files, frames) = reframe_frames(p, c);
        let shape = reframe_shape(p, c, &media);
        let follows = match reference {
            Some(area) => {
                let at = match at {
                    Some(t) => resolve(p, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                reframe_reference(p, c, (&shape, &frames), area, at)?
            }
            None => {
                let (span, rate) = ops::motion::file_frames(p, c);
                let look = Look {
                    side: *size,
                    model: *model,
                    ..subject_look(&media, rate, span)
                };
                Follows::Subject {
                    subject: *subject,
                    look,
                    span,
                    rate,
                }
            }
        };
        out.push(ReframePlan {
            id,
            media,
            follows,
            files,
            frames,
            shape,
            rules,
            download: *download,
        });
    }
    Ok(out)
}

fn reframe_move(env: &dyn Env, r: &ReframePlan) -> Result<crate::reframe::Moved> {
    let mut frames = r.frames.clone();
    let seen = match &r.follows {
        Follows::Subject {
            subject,
            look,
            span,
            rate,
        } => {
            let found = match subject {
                Some(s) => env.subjects(&r.media, *s, *look, r.download)?,
                None => env.salience(&r.media, *look, r.download)?,
            };
            let origin = r.media.origin();
            let shown = |f: i64| crate::motion::shown_time(origin, *rate, f);
            let cuts: Vec<bool> = (0..r.files.len())
                .map(|t| t > 0 && found.cut(shown(r.files[t - 1]), shown(r.files[t])))
                .collect();
            for (f, cut) in frames.iter_mut().zip(&cuts) {
                f.cut = *cut;
            }
            match subject {
                Some(s) => {
                    let rules = crate::motion::Join::of(*s);
                    let paths = crate::motion::joined(&found, origin, *rate, *span, &rules);
                    crate::reframe::found(&paths, &r.files, &cuts)
                }
                None => {
                    let times: Vec<f64> = r.files.iter().map(|&f| shown(f)).collect();
                    crate::reframe::salient(&found, &times)
                }
            }
        }
        Follows::Reference { plan, follow, base } => {
            let found = env.tracked(&r.media, plan, follow.clone(), r.download)?;
            crate::reframe::tracked(&found, *base, &r.files)
        }
    };
    for (f, s) in frames.iter_mut().zip(seen) {
        f.seen = s;
    }
    Ok(crate::reframe::moved(&frames, &r.shape, &r.rules))
}

pub type SalientLook = (Media, Look, bool);

pub enum ReframeLook {
    Subject(SubjectLook),
    Salient(SalientLook),
    Track(Box<TrackLook>),
}

pub fn reframe_looks(p: &Project, request: &Request, playhead: Option<i64>) -> Vec<ReframeLook> {
    let plans = reframe_plans(p, request, playhead).unwrap_or_default();
    plans
        .into_iter()
        .map(|r| match r.follows {
            Follows::Subject {
                subject: Some(subject),
                look,
                ..
            } => ReframeLook::Subject((r.media, subject, look, r.download)),
            Follows::Subject {
                subject: None,
                look,
                ..
            } => ReframeLook::Salient((r.media, look, r.download)),
            Follows::Reference { plan, follow, .. } => {
                ReframeLook::Track(Box::new((r.media, *plan, follow, r.download)))
            }
        })
        .collect()
}

fn ready_retimes(env: &dyn Env, p: &Project, ids: &[String]) -> Result<()> {
    for r in ops::ai_retimes(p, ids) {
        env.interpolator(r, true)?;
    }
    Ok(())
}

fn ready_smooth(env: &dyn Env, kind: &crate::model::PictureTransition) -> Result<()> {
    if let crate::model::PictureTransition::SmoothCut { process, .. } = kind
        && process.retime().ai()
    {
        env.interpolator(process.retime(), true)?;
    }
    Ok(())
}

fn checked_lut(env: &dyn Env, path: &Path) -> Result<Option<PathBuf>> {
    if path.as_os_str().is_empty() {
        return Ok(None);
    }
    let bytes = env.read_file(path)?;
    crate::cube::read(path, &bytes).map_err(Error::invalid)?;
    Ok(Some(path.to_path_buf()))
}

fn monitor_lut(
    env: &dyn Env,
    (path, follows): (Option<&Path>, bool),
    (lut_key, follow_key): (&str, &str),
) -> Result<Option<crate::model::MonitorLut>> {
    use crate::model::MonitorLut;
    Ok(match (path, follows) {
        (Some(_), true) => {
            return Err(Error::usage(format!(
                "give {lut_key} or {follow_key}, not both"
            )));
        }
        (Some(path), false) => Some(match checked_lut(env, path)? {
            Some(path) => MonitorLut::File(path),
            None => MonitorLut::None,
        }),
        (None, true) => Some(MonitorLut::VideoMonitor),
        (None, false) => None,
    })
}

fn set_drop_frame(p: &mut Project, on: bool) -> Result<()> {
    let was = p.settings.clone();
    p.settings.set_drop_frame(on)?;
    for t in p.timelines.iter_mut().filter(|t| t.own.is_none()) {
        t.start_tc = p.settings.relabel(t.start_tc, &was);
    }
    Ok(())
}

fn require_no_timelines(p: &Project, what: &str) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(format!(
            "close the open compound clip before changing the project {what}"
        )));
    }
    if !p.timelines.is_empty() {
        return Err(Error::invalid(format!(
            "the project {what} can only change while the project has no timelines"
        )));
    }
    Ok(())
}

fn project_set(p: &mut Project, set: &ProjectSet, env: &dyn Env) -> Result<()> {
    macro_rules! set_opt {
        ($($field:ident),+ $(,)?) => {
            $(if let Some(v) = set.$field { p.settings.$field = v; })+
        };
    }
    if let Some(fps) = set.fps.filter(|&f| f != p.settings.fps) {
        require_no_timelines(p, "frame rate")?;
        let rate = p.settings.fps;
        p.settings.set_fps(fps);
        groups_to_rate(p, rate);
        p.settings.auto_format = false;
    }
    if set.width.is_some() || set.height.is_some() {
        (p.settings.width, p.settings.height) = crate::model::timeline_size(
            set.width.unwrap_or(p.settings.width),
            set.height.unwrap_or(p.settings.height),
        );
        p.settings.auto_format = false;
    }
    if let Some(sr) = set.sample_rate {
        if !(8_000..=192_000).contains(&sr) {
            return Err(Error::invalid("sample rate must be 8000..192000"));
        }
        p.settings.sample_rate = sr;
    }
    if let Some(ch) = set.channels {
        let most = crate::model::Settings::MOST_CHANNELS;
        if !(1..=most).contains(&ch) {
            return Err(Error::invalid(format!("channels must be 1..{most}")));
        }
        p.settings.channels = ch;
    }
    set_opt!(
        position_lock,
        ripple_on,
        automation_follows_edit,
        automation_mode,
        automation_touch,
        automation_on_stop,
        use_proxies,
        timeline_colors,
        output_colors,
        scaling,
        resize_filter,
        retime,
        upscaler,
        render_cache,
        remote_versions,
        loudness_scale,
    );
    if let Some(list) = &set.automation_enables {
        p.settings.automation_enables = (crate::automation::Param::ALL.into_iter())
            .filter(|x| list.contains(x))
            .collect();
    }
    if let Some(d) = set.drop_frame.filter(|&d| d != p.settings.drop_frame) {
        require_no_timelines(p, "drop-frame")?;
        set_drop_frame(p, d)?;
    }
    for (src, dst) in [
        (&set.input_lut, &mut p.settings.input_lut),
        (&set.output_lut, &mut p.settings.output_lut),
        (&set.video_monitor_lut, &mut p.settings.video_monitor_lut),
    ] {
        if let Some(path) = src {
            *dst = checked_lut(env, path)?;
        }
    }
    let viewer = (set.color_viewer_lut.as_deref(), set.color_viewer_follows);
    if let Some(lut) = monitor_lut(env, viewer, ("color_viewer_lut", "color_viewer_follows"))? {
        p.settings.color_viewer_lut = lut;
    }
    let scopes = (set.scopes_lut.as_deref(), set.scopes_follow);
    if let Some(lut) = monitor_lut(env, scopes, ("scopes_lut", "scopes_follow"))? {
        p.settings.scopes_lut = lut;
    }
    if let Some(profile) = set.dynamics_profile {
        let last = crate::grade_keys::LAST_PROFILE;
        if profile.start > last || profile.end > last {
            return Err(Error::invalid(format!(
                "the dynamics profile's start and end must be from 0 to {last}"
            )));
        }
        p.settings.dynamics_profile = profile;
    }
    if let Some(keys) = set.apply_keys {
        if keys == crate::model::ApplyKeys::CurrentFrame {
            return Err(Error::invalid(
                "apply_keys is `none`, `source_timecode` or `start_frames`",
            ));
        }
        p.settings.apply_keys = keys;
    }
    if let Some(n) = set.preserve_nodes {
        let most = ops::grade::PRESERVED_NODES;
        if n > most {
            return Err(Error::invalid(format!(
                "preserve_nodes is from 0 to {most}"
            )));
        }
        p.settings.preserve_nodes = n;
    }
    if let Some(names) = &set.version_names {
        let names: Vec<String> = (names.iter())
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .collect();
        let most = ops::grade_versions::VERSION_NAMES;
        if names.len() > most {
            return Err(Error::invalid(format!("give {most} version names at most")));
        }
        p.settings.version_names = names;
    }
    if let Some(names) = &set.node_stack_layers {
        let most = ops::grade::NODE_STACK_LAYERS;
        if names.is_empty() || names.len() > most {
            return Err(Error::invalid(format!(
                "give 1 to {most} node stack layer names"
            )));
        }
        if names.iter().any(|n| n.trim().is_empty()) {
            return Err(Error::invalid("a node stack layer needs a name"));
        }
        let count = names.len();
        if count != p.settings.node_stack_layers.len() {
            ops::grade::count_layers(p, count);
        }
        p.settings.node_stack_layers = names.iter().map(|n| n.trim().to_owned()).collect();
    }
    if let Some(target) = set.target_loudness {
        let range = ops::normalize::LOUDNESS;
        if !range.contains(&target) {
            return Err(Error::invalid(format!(
                "target_loudness {target} LUFS is outside {}..{}",
                range.start(),
                range.end()
            )));
        }
        p.settings.target_loudness = target;
    }
    if let Some(fillers) = &set.fillers {
        crate::preferences::set_fillers(&mut p.settings.fillers, fillers)?;
    }
    if let Some(raw) = &set.camera_raw {
        raw.validate()?;
        p.settings.camera_raw = (**raw).clone();
    }
    Ok(())
}

fn raw_target(p: &Project, clip: Option<&ClipRef>, playhead: Option<i64>) -> Result<String> {
    match clip {
        Some(r) => resolve_clip(p, r, playhead),
        None => {
            let t = playhead.ok_or_else(|| Error::usage("give `clip`: there is no playhead"))?;
            ops::gallery::graded_clip(p, t)
        }
    }
}

fn raw_targets(
    p: &Project,
    clips: Option<&OneOrMany<ClipRef>>,
    playhead: Option<i64>,
) -> Result<Vec<String>> {
    match clips {
        Some(refs) => resolve_clips(p, &refs.to_vec(), playhead),
        None => Ok(vec![raw_target(p, None, playhead)?]),
    }
}

fn clip_raw_media<'a>(
    p: &'a Project,
    id: &str,
) -> Result<(&'a Clip, &'a Media, &'a crate::camera_raw::RawInfo)> {
    let clip = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if !clip.video || clip.media.is_empty() {
        return Err(Error::invalid(format!(
            "clip {id} is not a Camera Raw clip"
        )));
    }
    let media = p
        .media(&clip.media)
        .ok_or_else(|| Error::not_found(format!("no media {}", clip.media)))?;
    let info = media
        .info
        .video
        .as_ref()
        .and_then(|v| v.raw.as_ref())
        .ok_or_else(|| Error::invalid(format!("clip {id} is not a Camera Raw clip")))?;
    Ok((clip, media, info))
}

fn raw_get_clip(p: &Project, id: &str) -> Result<Value> {
    let (clip, media, info) = clip_raw_media(p, id)?;
    let resolved = crate::camera_raw::ResolvedCameraRaw::resolve(
        &p.settings.camera_raw,
        clip.camera_raw.as_ref(),
        info,
        false,
    );
    let sidecar_path = (info.format == crate::camera_raw::RawFormat::BlackmagicRaw)
        .then(|| crate::camera_raw::sidecar_path(&media.path));
    Ok(json!({
        "clip": clip.id,
        "media": media.id,
        "format": info.format,
        "info": info,
        "raw": clip.camera_raw,
        "resolved": resolved,
        "project": p.settings.camera_raw,
        "sidecar_path": sidecar_path,
    }))
}

fn raw_set_clip(p: &mut Project, id: &str, raw: &crate::camera_raw::ClipCameraRaw) -> Result<()> {
    let format = clip_raw_media(p, id)?.2.format;
    raw.validate(format)?;
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    p.tracks[ti].clips[ci].camera_raw = (!raw.is_default()).then(|| raw.clone());
    Ok(())
}

fn raw_reset_clip(p: &mut Project, id: &str) -> Result<()> {
    let _ = clip_raw_media(p, id)?;
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    p.tracks[ti].clips[ci].camera_raw = None;
    Ok(())
}

fn raw_sidecar(
    p: &mut Project,
    id: &str,
    action: crate::request::SidecarAction,
    env: &dyn Env,
    dry_run: bool,
) -> Result<Value> {
    let (media_id, media_path, resolved_braw, base_braw) = {
        let (clip, media, info) = clip_raw_media(p, id)?;
        if info.format != crate::camera_raw::RawFormat::BlackmagicRaw {
            return Err(Error::invalid(
                "sidecar files apply only to Blackmagic RAW clips",
            ));
        }
        let resolved = crate::camera_raw::ResolvedCameraRaw::resolve(
            &p.settings.camera_raw,
            clip.camera_raw.as_ref(),
            info,
            false,
        );
        let crate::camera_raw::ResolvedRawParams::BlackmagicRaw(braw) = resolved.params else {
            return Err(Error::invalid(
                "sidecar files apply only to Blackmagic RAW clips",
            ));
        };
        (
            media.id.clone(),
            media.path.clone(),
            braw,
            info.default_braw(),
        )
    };
    let path = crate::camera_raw::sidecar_path(&media_path);
    match action {
        crate::request::SidecarAction::Save => {
            let bytes = crate::camera_raw::format_braw_sidecar(&resolved_braw)?;
            if !dry_run {
                env.write_file(&path, &bytes)?;
            }
            if let Some(m) = p.media.iter_mut().find(|m| m.id == media_id)
                && let Some(raw) = m.info.video.as_mut().and_then(|v| v.raw.as_mut())
            {
                raw.sidecar = true;
                raw.braw_default = Some(resolved_braw.clone());
                raw.exposure = resolved_braw.exposure;
                raw.color_temp = resolved_braw.color_temp;
                raw.tint = resolved_braw.tint;
                if let Some(iso) = resolved_braw.iso {
                    raw.iso = Some(iso);
                }
            }
            Ok(json!({ "path": path, "action": "save" }))
        }
        crate::request::SidecarAction::Reload => {
            let bytes = env.read_file(&path)?;
            let parsed = crate::camera_raw::parse_braw_sidecar(&bytes, &base_braw)?;
            if let Some(m) = p.media.iter_mut().find(|m| m.id == media_id)
                && let Some(raw) = m.info.video.as_mut().and_then(|v| v.raw.as_mut())
            {
                raw.sidecar = true;
                raw.braw_default = Some(parsed.clone());
                raw.exposure = parsed.exposure;
                raw.color_temp = parsed.color_temp;
                raw.tint = parsed.tint;
                if let Some(iso) = parsed.iso {
                    raw.iso = Some(iso);
                }
            }
            Ok(json!({ "path": path, "action": "reload", "settings": parsed }))
        }
    }
}

fn proxy_longest(width: Option<u32>, default: u32) -> Result<u32> {
    match width {
        None => Ok(default),
        Some(n) if (16..=7680).contains(&n) && n % 2 == 0 => Ok(n),
        Some(n) => Err(Error::invalid(format!(
            "proxy width {n} must be even, from 16 to 7680"
        ))),
    }
}

fn proxy_targets(p: &Project, media: Option<&OneOrMany<String>>) -> Result<Vec<String>> {
    let mut ids = match media {
        None => p
            .pool_media()
            .filter(|m| m.info.video.is_some() && !m.is_still())
            .map(|m| m.id.clone())
            .collect(),
        Some(listed) => {
            let ids = listed.to_vec();
            if ids.is_empty() {
                return Err(Error::usage(
                    "name the media to proxy, or omit them to proxy every video",
                ));
            }
            for id in &ids {
                let m = p
                    .pooled(id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
                if m.info.video.is_none() {
                    return Err(Error::invalid(format!(
                        "{id} has no picture to make a proxy of"
                    )));
                }
                if m.is_still() {
                    return Err(Error::invalid(format!(
                        "{id} is a still; stills play from the original picture"
                    )));
                }
            }
            ids
        }
    };
    let mut seen = Vec::new();
    ids.retain(|id| {
        if seen.contains(id) {
            false
        } else {
            seen.push(id.clone());
            true
        }
    });
    Ok(ids)
}

fn proxy_generate(
    p: &mut Project,
    env: &dyn Env,
    media: Option<&OneOrMany<String>>,
    width: Option<u32>,
    auto: bool,
    dry_run: bool,
) -> Result<Value> {
    let rules = env.proxy_rules();
    let longest = proxy_longest(width, rules.size)?;
    let mut ids = proxy_targets(p, media)?;
    let dir = env.proxy_dir();
    let lost = |m: &Media| {
        m.fresh_proxy()
            .filter(|x| !env.proxy_present(&x.path_in(&dir)))
            .cloned()
    };
    if auto {
        ids.retain(|id| {
            p.media(id)
                .is_some_and(|m| rules.wants(m) && (m.fresh_proxy().is_none() || lost(m).is_some()))
        });
    }
    let mut proxies = Vec::new();
    for id in ids {
        let item = p.media(&id).expect("checked").clone();
        let like = auto.then(|| lost(&item)).flatten();
        let (size, codec) = match &like {
            Some(x) => (x.width.max(x.height), Some(x.codec.as_str())),
            None => (longest, None),
        };
        let made = env.generate_proxy(&item, size, codec, &dir, dry_run)?;
        let file = made
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let entry = Proxy {
            file,
            source_size: item.size,
            source_mtime_ns: item.mtime_ns,
            width: made.width,
            height: made.height,
            codec: made.codec,
            color_space: item.color_space,
        };
        let m = p.media.iter_mut().find(|m| m.id == id).expect("checked");
        if let Some(old) = m.proxy.take()
            && old.file != entry.file
            && !dry_run
        {
            env.remove_proxy_file(&old.path_in(&dir))?;
        }
        m.proxy = Some(entry);
        let mut done = json!({
            "media": id,
            "path": made.path,
            "width": made.width,
            "height": made.height,
        });
        if let Some(how) = made.made_with {
            done["made_with"] = json!(how);
        }
        if let Some(copies) = made.copies {
            done["copies"] = json!(copies);
        }
        proxies.push(done);
    }
    Ok(json!({ "proxies": proxies }))
}

fn proxy_remove(
    p: &mut Project,
    env: &dyn Env,
    media: Option<&OneOrMany<String>>,
    dry_run: bool,
) -> Result<Value> {
    let ids = match media {
        None => p
            .media
            .iter()
            .filter(|m| m.proxy.is_some())
            .map(|m| m.id.clone())
            .collect(),
        Some(listed) => {
            let ids = listed.to_vec();
            if ids.is_empty() {
                return Err(Error::usage(
                    "name the media whose proxies to remove, or omit them to remove every proxy",
                ));
            }
            for id in &ids {
                p.pooled(id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            }
            ids
        }
    };
    let mut cleared = Vec::new();
    let dir = env.proxy_dir();
    for id in ids {
        let m = p.media.iter_mut().find(|m| m.id == id).expect("checked");
        let Some(old) = m.proxy.take() else {
            continue;
        };
        if !dry_run {
            env.remove_proxy_file(&old.path_in(&dir))?;
        }
        cleared.push(id);
    }
    Ok(json!({ "cleared": cleared }))
}

pub fn query(
    p: &Project,
    history: &Labels,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    let swapped = ops::layers::swapped(p, request)?;
    let p = swapped.as_ref().unwrap_or(p);
    let tc = |f: i64| p.timecode(f);
    Ok(match request {
        Request::ProjectGet {} => {
            serde_json::to_value(p).map_err(|e| Error::internal(e.to_string()))?
        }
        Request::ProjectSummary {} => json!({
            "rev": p.rev,
            "settings": p.settings,
            "media": p.pool_media().count(),
            "clips": p.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
            "tracks": p.tracks.iter().map(|t| &t.id).collect::<Vec<_>>(),
            "duration": p.end(),
            "duration_tc": tc(p.end()),
            "marks": p.marks,
            "markers": p.markers.len(),
            "subtitles": p.subtitles.iter().map(|t| json!({
                "track": t.id, "name": t.display_name(), "cues": t.cues.len(), "shown": t.shown,
            })).collect::<Vec<_>>(),
            "bins": p.bins,
            "groups": p.groups.len(),
            "tape_marks": p.tape_marks,
        }),
        Request::MediaList {} => {
            json!(
                p.pool_media()
                    .map(|m| media_json(p, m, env, &env.proxy_dir()))
                    .collect::<Vec<_>>()
            )
        }
        Request::MediaDetails { media } => {
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            let mut v = serde_json::to_value(env.media_details(m)?).unwrap_or_default();
            v["media"] = json!(m.id);
            v["path"] = json!(m.path);
            v["size"] = json!(m.size);
            v
        }
        Request::MulticamLayout {
            media,
            sync,
            full_extents,
            group,
        } => {
            json!(crate::multicam::layout(
                p,
                env,
                &media.to_vec(),
                *sync,
                *full_extents,
                match group {
                    true => crate::analysis::Listen::EveryChannel,
                    false => crate::analysis::Listen::FirstChannel,
                }
            )?)
        }
        Request::MulticamList {} => {
            json!(
                p.groups
                    .iter()
                    .map(|g| crate::multicam::group_json(p, g))
                    .collect::<Vec<_>>()
            )
        }
        Request::MulticamRows { bin, at } => {
            let at = match at {
                Some(t) => Some(resolve(p, t, playhead)?),
                None => playhead,
            };
            json!(crate::multicam::sync_rows(
                p,
                bin.as_deref().unwrap_or_default(),
                need(at, "at")?
            )?)
        }
        Request::MediaGet { media } => {
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            let mut v = media_json(p, m, env, &env.proxy_dir());
            v["info"] = serde_json::to_value(&m.info).unwrap_or_default();
            let pooled = p
                .pool_compounds()
                .filter(|k| p.compound_holds_media(&k.id, media));
            let users = p.clips_using(media).map(|c| &c.id);
            let timelines = p.timelines_using(media).map(|t| &t.id);
            v["used_by"] = json!(
                users
                    .chain(pooled.map(|k| &k.id))
                    .chain(timelines)
                    .collect::<Vec<_>>()
            );
            v
        }
        Request::Probe { path } => {
            let probed = env.probe(path)?;
            json!({ "path": probed.path, "size": probed.size, "info": probed.info })
        }
        Request::TimelineGet { range } => {
            let (a, b) = match range {
                Some(r) => ctx(p, playhead).range(r)?,
                None => (0, p.end()),
            };
            timeline_json(p, a, b)
        }
        Request::TimelineAt { at } => {
            let at = resolve(p, at, playhead)?;
            let items: Vec<Value> = p
                .tracks
                .iter()
                .filter_map(|t| t.clip_at(at).map(|ci| (t, &t.clips[ci])))
                .map(|(t, c)| {
                    let mut v = clip_json(p, c, p.media(&c.media), &t.id);
                    v["source_frame"] = json!(c.source_at(at));
                    if ops::motion::takes(c) {
                        let clock = crate::render::FileClock::of(p, c);
                        v["file_frame"] = json!(clock.frame(c.content_at(at)));
                    }
                    v
                })
                .collect();
            json!({ "at": at, "at_tc": tc(at), "clips": items })
        }
        Request::KeyframesList { clips } => {
            let ids = clips
                .as_ref()
                .map(|c| resolve_holders(p, &c.to_vec(), playhead))
                .transpose()?;
            ops::keyframes::list(p, ids.as_deref())?
        }
        Request::AutomationCopy {
            track,
            param,
            at,
            range,
        } => {
            let pick = automation_pick(p, playhead, at.as_ref(), range.as_ref())?;
            let copied = ops::automation::copy(p, track, *param, &pick)?;
            json!({ "track": track, "automation": copied })
        }
        Request::KeyframesCopy { clip, keys } => {
            let id = resolve_holder(p, clip, playhead)?;
            let picks = ops::keyframes::chosen(p, &id, keys.as_deref())?;
            json!({ "clip": id, "keyframes": ops::keyframes::copy(p, &id, &picks)? })
        }
        Request::TimelineEditPoints {} => {
            let points = p
                .track(ops::MAIN)
                .map(|t| t.edit_points())
                .unwrap_or_default();
            json!(
                points
                    .iter()
                    .map(|&f| json!({ "frame": f, "tc": tc(f) }))
                    .collect::<Vec<_>>()
            )
        }
        Request::TrackList {} => json!(
            p.tracks
                .iter()
                .map(|t| {
                    let mut v = json!({
                        "id": t.id, "kind": t.kind, "clips": t.clips.len(),
                        "locked": t.locked, "muted": t.muted, "solo": t.solo,
                        "volume_db": t.volume_db, "sync_lock": t.sync_lock,
                        "auto_select": t.auto_select,
                    });
                    if let Some(c) = &t.color {
                        v["color"] = json!(c);
                    }
                    if t.position_lock {
                        v["position_lock"] = json!(true);
                    }
                    if t.kind == crate::model::TrackKind::Video {
                        v["video_enabled"] = json!(t.video_enabled);
                        v["render_cache"] = json!(t.render_cache);
                    } else {
                        v["solo_safe"] = json!(t.solo_safe);
                        v["format"] = json!(t.format);
                        v["pan"] = json!(t.pan);
                        v["pan_on"] = json!(t.pan_on);
                        v["inserts"] = json!(t.inserts);
                        v["effects_in"] = json!(t.effects_in);
                        v["effects_order"] = json!(t.effects_order);
                        v["trim_db"] = json!(t.trim_db);
                        v["polarity"] = json!(t.polarity);
                        v["automation_armed"] = json!(t.automation_armed);
                        v["monitor"] = json!(t.monitor);
                        v["adc"] = json!(t.adc);
                        v["adc_latency"] =
                            json!(ops::track_latency_samples(t, p.flat_settings().sample_rate));
                        if p.compound_path.is_empty() {
                            v["outputs"] = json!(t.outputs);
                            v["sends"] = json!(t.sends);
                            v["vca"] = json!(t.vca);
                            v["heard_db"] = json!(p.fader_db(t));
                        }
                    }
                    if let Some(n) = &t.name {
                        v["name"] = json!(n);
                    }
                    if let Some(d) = &t.duck {
                        v["duck"] = d.shown();
                    }
                    v
                })
                .chain(p.subtitles.iter().map(|t| {
                    json!({
                        "id": t.id, "kind": "subtitle", "cues": t.cues.len(),
                        "locked": t.locked, "shown": t.shown, "name": t.display_name(),
                        "language": t.language,
                    })
                }))
                .collect::<Vec<_>>()
        ),
        Request::BusList {} => ops::buses::list(p),
        Request::VcaList {} => ops::vcas::list(p),
        Request::AutomationList { track } => ops::automation::list(p, track.as_deref())?,
        Request::BinsList {} => json!(p.bins),
        Request::TimelineList {} => ops::timelines::list(p),
        Request::RenderList {} => ops::render::list(p),
        Request::GradeCopy { target, node } => match node {
            Some(n) => {
                let of = target_of(p, target, playhead)?;
                json!({ "settings": ops::grade::copy(p, &of, *n)? })
            }
            None => {
                let r = match (&target.clip, target.timeline, target.layer, target.group) {
                    (Some(r), false, None, None) => r,
                    _ => {
                        return Err(Error::usage(
                            "give `node`, or only `clip` to copy the whole clip grade",
                        ));
                    }
                };
                let id = resolve_clip(p, r, playhead)?;
                json!({ "clip": id, "grade": ops::grade::copy_whole(p, &id)? })
            }
        },
        Request::GradeWindowCopy {
            target,
            node,
            window,
            at,
        } => {
            let of = target_of(p, target, playhead)?;
            let at = time_or_playhead(p, at.as_ref(), playhead)?;
            json!({ "settings": ops::grade_windows::copy(p, &of, (*node, *window), at)? })
        }
        Request::RawGet { clip } => {
            let id = raw_target(p, clip.as_ref(), playhead)?;
            raw_get_clip(p, &id)?
        }
        Request::GradeGet { target, at } => {
            let of = target_of(p, target, playhead)?;
            let at = at.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            ops::grade::get(p, &of, at)?
        }
        Request::GalleryGet {} => {
            let pg = env.load_powergrades()?;
            ops::gallery::get(p, &pg, &env.stills_dir(), &env.powergrades_dir())
        }
        Request::GalleryAlbumList {} => {
            let pg = env.load_powergrades()?;
            ops::gallery::albums(p, &pg)
        }
        Request::ColorGroupGet {} => ops::color_groups::get(p),
        Request::GalleryMemoryList {} => ops::gallery::memories(p, &env.stills_dir()),
        Request::PictureGet { clip } => {
            let id = resolve_clip(p, clip, playhead)?;
            ops::picture::get(p, &id)?
        }
        Request::MotionList { clips, at, samples } => {
            let ids = clips
                .as_ref()
                .map(|c| resolve_clips(p, &c.to_vec(), playhead))
                .transpose()?;
            let at = at.as_ref().map(|t| resolve(p, t, playhead)).transpose()?;
            ops::motion::list(p, ids.as_deref(), at, *samples)?
        }
        Request::TitlesList { track, range } => {
            let (a, b) = match range {
                Some(r) => ctx(p, playhead).range(r)?,
                None => (0, i64::MAX),
            };
            if let Some(id) = track
                && p.track(id).is_none_or(|t| t.kind != TrackKind::Video)
            {
                return Err(Error::not_found(format!("no video track {id}")));
            }
            json!(
                p.tracks
                    .iter()
                    .filter(|t| track.as_ref().is_none_or(|id| *id == t.id))
                    .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
                    .filter(|(_, c)| c.start < b && c.end() > a)
                    .filter_map(|(t, c)| {
                        let title = c.title.as_ref()?;
                        Some(json!({
                            "clip": c.id,
                            "track": t.id,
                            "start": c.start,
                            "end": c.end(),
                            "start_tc": tc(c.start),
                            "end_tc": tc(c.end()),
                            "enabled": c.enabled,
                            "title": title,
                        }))
                    })
                    .collect::<Vec<_>>()
            )
        }
        Request::GeneratorsList { track, range } => {
            let (a, b) = match range {
                Some(r) => ctx(p, playhead).range(r)?,
                None => (0, i64::MAX),
            };
            if let Some(id) = track
                && p.track(id).is_none_or(|t| t.kind != TrackKind::Video)
            {
                return Err(Error::not_found(format!("no video track {id}")));
            }
            json!(
                p.tracks
                    .iter()
                    .filter(|t| track.as_ref().is_none_or(|id| *id == t.id))
                    .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
                    .filter(|(_, c)| c.start < b && c.end() > a)
                    .filter_map(|(t, c)| {
                        let g = c.generator.as_ref()?;
                        Some(json!({
                            "clip": c.id,
                            "track": t.id,
                            "start": c.start,
                            "end": c.end(),
                            "start_tc": tc(c.start),
                            "end_tc": tc(c.end()),
                            "enabled": c.enabled,
                            "generator": crate::generators::shown(g),
                        }))
                    })
                    .collect::<Vec<_>>()
            )
        }
        Request::SubtitlesList { track, range } => {
            let (a, b) = match range {
                Some(r) => ctx(p, playhead).range(r)?,
                None => (0, i64::MAX),
            };
            let tracks: Vec<&crate::model::SubtitleTrack> = match track {
                Some(id) => vec![
                    p.subtitle_track(id)
                        .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?,
                ],
                None => p.subtitles.iter().collect(),
            };
            json!(
                tracks
                    .iter()
                    .map(|t| json!({
                        "track": t.id,
                        "name": t.display_name(),
                        "language": t.language,
                        "shown": t.shown,
                        "locked": t.locked,
                        "cues": t.cues
                            .iter()
                            .filter(|c| c.start < b && c.end() > a)
                            .map(|c| {
                                let mut v = serde_json::to_value(c).unwrap_or_default();
                                v["end"] = json!(c.end());
                                v["start_tc"] = json!(tc(c.start));
                                v["end_tc"] = json!(tc(c.end()));
                                v
                            })
                            .collect::<Vec<_>>(),
                    }))
                    .collect::<Vec<_>>()
            )
        }
        Request::MediaTranscribe {
            media,
            stream,
            speech,
            again,
        } => {
            let ask = MediaTranscribeParams {
                media,
                stream: *stream,
                again: *again,
                asked: speech.to_asked(),
            };
            run_media_transcribe(p, None, env, &ask)?
        }
        Request::AnalyzeWords {
            media,
            stream,
            clips,
            range,
            tracks,
            speech,
        } => {
            if media.is_some() || clips.is_some() {
                if range.is_some() || tracks.is_some() {
                    return Err(Error::usage(
                        "`media` and `clips` read transcripts, `range` and `tracks` hear the \
                         timeline: give one or the other",
                    ));
                }
                let mut out = Vec::new();
                for target in targets(p, media, clips, playhead, true)? {
                    let m = target.media(p)?;
                    let stream = match &target {
                        Target::Media(m) => match stream {
                            Some(s) => *s,
                            None => (0..m.info.audio.len() as u32)
                                .find(|s| env.transcripts(m, *s).is_ok_and(|k| !k.is_empty()))
                                .unwrap_or(0),
                        },
                        Target::Clip(c) => c
                            .audio
                            .as_ref()
                            .map(|a| a.stream)
                            .ok_or_else(|| Error::invalid(format!("{} has no sound", c.id)))?,
                    };
                    let kept = env.transcripts(m, stream)?;
                    let chosen = transcripts::chosen(&kept, transcripts::choice(m, stream))
                        .ok_or_else(|| {
                            Error::invalid(format!(
                                "{} has no transcript: transcribe it first (media.transcribe)",
                                m.id
                            ))
                        })?;
                    let speech_out = &chosen.speech;
                    let timed = transcript::spoken(speech_out).map_err(Error::invalid)?;
                    let tongue = filler_language(&speech.language, speech_out);
                    let (fillers, fillers_from) = filler_words(p, env, tongue.as_deref());
                    let placed: Vec<_> = (target.spans(p)?.iter())
                        .flat_map(|span| analysis::words_in(span, &timed, m.skipped()))
                        .collect();
                    let words: Vec<Value> = placed
                        .iter()
                        .map(|&(i, a, b)| {
                            let w = &timed[i];
                            let mut v = word_json(w, a, b, &fillers);
                            v["file_time"] = json!([w.start, w.end]);
                            let run = speech_out.speakers.as_deref();
                            if let Some(person) = p.speakers.word(&m.id, stream, run, w) {
                                if let Some(n) = w.speaker {
                                    v["speaker"] = json!(n);
                                }
                                v["name"] = json!(p.speakers.name(&person));
                                v["person"] = json!(person);
                            }
                            v
                        })
                        .collect();
                    out.push(target.json(
                        p,
                        json!({
                            "media": m.id,
                            "stream": stream,
                            "words": words,
                            "model": speech_out.model,
                            "language": speech_out.language,
                            "filler_language": tongue,
                            "filler_words": fillers,
                            "fillers_from": fillers_from,
                            "transcript": chosen.key,
                            "transcripts": kept_json(stream, &kept, &chosen.key),
                            "differences": differences_json(&timed, &kept, &placed),
                        }),
                    ));
                }
                return Ok(json!(out));
            }
            let (a, b) = transcribed_range(p, range.as_ref(), playhead)?;
            let heard = heard_tracks(p, tracks.as_deref())?;
            let asked = speech.to_asked();
            upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
            let speech = env.transcribe(&sound_plan(p, a, b, &heard)?, &asked)?;
            let timed = transcript::spoken(&speech).map_err(Error::invalid)?;
            let tongue = filler_language(&None, &speech);
            let (fillers, fillers_from) = filler_words(p, env, tongue.as_deref());
            let words: Vec<Value> = timed
                .iter()
                .flat_map(|w| {
                    transcript::word_frames(std::slice::from_ref(w), p.fps(), a, b)
                        .into_iter()
                        .map(|(_, start, end)| {
                            let mut v = word_json(w, start, end, &fillers);
                            if let (Some(n), Some(run)) = (w.speaker, &speech.speakers) {
                                let person = crate::speakers::heard_person(run, n);
                                v["speaker"] = json!(n);
                                v["name"] = json!(p.speakers.name(&person));
                                v["person"] = json!(person);
                            }
                            v
                        })
                })
                .collect();
            let mut warnings = speech.warnings.clone();
            if words.is_empty() {
                warnings.push("no speech found".into());
            }
            json!({
                "words": words,
                "from": a,
                "to": b,
                "heard": sounding(p, &heard),
                "model": speech.model,
                "device": speech.device,
                "language": speech.language,
                "filler_language": tongue,
                "filler_words": fillers,
                "fillers_from": fillers_from,
                "timing": speech.timing,
                "pieces": speech.pieces,
                "longest_piece": speech.longest_piece,
                "warnings": warnings,
                "notes": speech.notes,
            })
        }
        Request::SubtitlesExport {
            out,
            track,
            format,
            range,
            timecode,
            overwrite,
        } => {
            let ti = match track {
                Some(id) => p
                    .subtitle_index(id)
                    .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?,
                None => ops::subtitles::shown(p)?,
            };
            let format = format
                .or_else(|| crate::subtitles::format_of(out))
                .ok_or_else(|| {
                    Error::usage(format!(
                        "{}: name a format (srt, vtt, ttml) or use one of their extensions",
                        out.display()
                    ))
                })?;
            if !overwrite && env.exists(out) {
                return Err(Error::invalid(format!(
                    "{} exists; pass overwrite to replace it",
                    out.display()
                )));
            }
            let span = match range {
                Some(r) => ctx(p, playhead).range(r)?,
                None => (0, i64::MAX),
            };
            let cues = ops::subtitles::collect(p, ti, span, timecode.unwrap_or(true));
            let t = &p.subtitles[ti];
            let written = crate::subtitles::write(
                &cues,
                format,
                &crate::subtitles::Writing {
                    language: t.language.as_deref(),
                    frame_rate: Some(p.fps().as_f64()),
                    positions: true,
                    style: &t.style,
                    timeline_height: p.height(),
                },
            );
            if !dry_run {
                env.write_file(out, written.text.as_bytes())?;
            }
            let mut answer =
                json!({ "path": out, "track": t.id, "format": format, "cues": cues.len() });
            if !written.warnings.is_empty() {
                answer["warnings"] = json!(written.warnings);
            }
            answer
        }
        Request::TimelineIndex {
            filter,
            tracks,
            out,
            columns,
            layout,
            overwrite,
        } => {
            ops::index::check(p, filter, tracks)?;
            if layout.is_some() && !columns.is_empty() {
                return Err(Error::usage("give columns or layout, not both"));
            }
            let layout_cols = match layout {
                Some(name) => Some(
                    env.index_layout(name)
                        .ok_or_else(|| Error::not_found(format!("no column layout {name:?}")))?
                        .columns,
                ),
                None => None,
            };
            let rows = ops::index::rows(p, filter, tracks, &|m| env.present(m));
            if let Some(out) = out {
                let sep = ops::index::separator(out)?;
                if !overwrite && env.exists(out) {
                    return Err(Error::invalid(format!(
                        "{} exists; pass overwrite to replace it",
                        out.display()
                    )));
                }
                let columns = match (layout_cols, columns.is_empty()) {
                    (Some(cols), _) => cols,
                    (None, true) => ops::index::IndexColumn::ALL.to_vec(),
                    (None, false) => columns.clone(),
                };
                if !dry_run {
                    env.write_file(out, ops::index::text(&rows, &columns, sep).as_bytes())?;
                }
            }
            json!({ "rows": rows })
        }
        Request::MarkersList {
            media: Some(_),
            clip: Some(_),
            ..
        } => return Err(Error::usage("give media or clip, not both")),
        Request::MarkersList {
            media: None,
            clip: None,
            all: true,
            color,
        } => {
            if let Some(c) = color {
                ops::check_marker_color(c)?;
            }
            json!(ops::index::marker_rows(p, color.as_deref(), true))
        }
        Request::MarkersList {
            media: None,
            clip: Some(clip_id),
            color,
            ..
        } => {
            if let Some(c) = color {
                ops::check_marker_color(c)?;
            }
            let c = p
                .tracks
                .iter()
                .flat_map(|t| t.every_clip())
                .find(|c| c.id == *clip_id)
                .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
            let rows: Vec<Value> = ops::index::clip_marker_instances(p, c)
                .into_iter()
                .filter(|(k, _, _, _)| color.as_deref().is_none_or(|want| k.color == want))
                .map(|(k, tl_at, tl_dur, _)| {
                    let mut v = serde_json::to_value(k).unwrap_or_default();
                    v["at_tc"] = json!(tc(tl_at));
                    v["timeline_at"] = json!(tl_at);
                    v["timeline_duration"] = json!(tl_dur);
                    v
                })
                .collect();
            json!(rows)
        }
        Request::MarkersList {
            media: None,
            clip: None,
            all: false,
            color,
        } => {
            if let Some(c) = color {
                ops::check_marker_color(c)?;
            }
            json!(
                p.markers
                    .iter()
                    .filter(|k| color.as_deref().is_none_or(|want| k.color == want))
                    .map(|k| {
                        let mut v = serde_json::to_value(k).unwrap_or_default();
                        v["at_tc"] = json!(tc(k.at));
                        v
                    })
                    .collect::<Vec<_>>()
            )
        }
        Request::MarkersList {
            media: Some(media),
            clip: None,
            color,
            ..
        } => {
            if let Some(c) = color {
                ops::check_marker_color(c)?;
            }
            let m = p
                .pooled(media)
                .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
            json!(
                m.markers
                    .iter()
                    .filter(|k| color.as_deref().is_none_or(|want| k.color == want))
                    .map(|k| {
                        let mut v = serde_json::to_value(k).unwrap_or_default();
                        v["at_tc"] = json!(p.clip_timecode(m, k.at));
                        v
                    })
                    .collect::<Vec<_>>()
            )
        }
        Request::MarkersExport {
            out,
            color,
            clips,
            overwrite,
        } => {
            let ext = out
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            if ext.as_deref() != Some("pdf") {
                return Err(Error::usage(format!(
                    "{}: the Markers Report goes to a .pdf file",
                    out.display()
                )));
            }
            if let Some(c) = color {
                ops::check_marker_color(c)?;
            }
            if !overwrite && env.exists(out) {
                return Err(Error::invalid(format!(
                    "{} exists; pass overwrite to replace it",
                    out.display()
                )));
            }
            let rows = ops::index::marker_rows(p, color.as_deref(), *clips);
            if !dry_run {
                let thumbs = env.marker_thumbs(p, &rows);
                let project_name = env.project_title().unwrap_or_else(|| "Untitled".into());
                let pdf = ops::markers_pdf::render(p, &project_name, &rows, &thumbs, now_ms());
                env.write_file(out, &pdf)?;
            }
            json!({ "out": out, "markers": rows.len() })
        }
        Request::MarksGet { media } => {
            let mark = |f: Option<i64>| f.map(|f| json!({ "frame": f, "tc": tc(f) }));
            let pairs = |marks: &Marks, at: &dyn Fn(Option<i64>) -> Option<Value>| {
                let mut v = json!({ "in": at(marks.mark_in), "out": at(marks.mark_out) });
                if let Some(a) = marks.audio {
                    v["audio"] = json!({ "in": at(a.mark_in), "out": at(a.mark_out) });
                }
                v
            };
            let mut out = pairs(&p.marks, &mark);
            if let Some(media) = media {
                let m = p
                    .pooled(media)
                    .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
                let clip =
                    |f: Option<i64>| f.map(|f| json!({ "frame": f, "tc": p.clip_timecode(m, f) }));
                out["source"] = pairs(&m.marks, &clip);
                out["preview"] = match ops::implied::implied(p, m, &m.marks) {
                    Some(i) => {
                        let (name, at) = match i {
                            ops::implied::Implied::TimelineIn(f) => ("timeline_in", tc(f)),
                            ops::implied::Implied::TimelineOut(f) => ("timeline_out", tc(f)),
                            ops::implied::Implied::SourceIn(f) => {
                                ("source_in", p.clip_timecode(m, f))
                            }
                            ops::implied::Implied::SourceOut(f) => {
                                ("source_out", p.clip_timecode(m, f))
                            }
                        };
                        json!({ "mark": name, "frame": i.frame(), "tc": at })
                    }
                    None => Value::Null,
                };
            }
            out
        }
        Request::HistoryGet { .. } => json!({
            "undo": history.undo.iter().rev().collect::<Vec<_>>(),
            "redo": history.redo.iter().rev().collect::<Vec<_>>(),
        }),
        Request::EditCopy {
            clips,
            range,
            cues,
            timeline,
            auto_select,
        } => {
            let owned;
            let src = match timeline {
                Some(q) => {
                    let mut view = p.clone();
                    ops::timelines::open(&mut view, q)?;
                    owned = view;
                    &owned
                }
                None => p,
            };
            let at = if timeline.is_some() { None } else { playhead };
            match (clips, range, cues) {
                (Some(clips), None, None) => {
                    let ids = resolve_clips(src, &clips.to_vec(), at)?;
                    let copied = ops::copy_clips(src, &ids)?;
                    let compounds = ops::compound::copied_compounds(src, &copied);
                    copied_json(src, copied, compounds)
                }
                (None, Some(range), None) => {
                    let (a, b) = ctx(src, at).range(range)?;
                    let copied = ops::copy_range_on(src, a, b, *auto_select)?;
                    let compounds = ops::compound::copied_compounds(src, &copied);
                    copied_json(src, copied, compounds)
                }
                (None, None, Some(cues)) => {
                    let ids = resolve_cues(src, &cues.to_vec(), at)?;
                    json!({ "cues": ops::subtitles::copy_cues(src, &ids)?, "fps": src.fps() })
                }
                _ => return Err(Error::usage("give `clips`, `range` or `cues`")),
            }
        }
        live if live.is_live() => {
            return Err(Error::no_instance(format!(
                "{} controls a running vidcut GUI; open the project with `vidcut -p FILE` \
                 (the CLI forwards to it automatically)",
                live.method()
            )));
        }
        Request::TimelineBoring { boring, jump } => {
            let (long, short) = analysis::boring(p, length(p, boring)?, length(p, jump)?);
            let item = |c: &Clip| {
                json!({
                    "clip": c.id, "start": c.start, "duration": c.duration,
                    "start_tc": tc(c.start), "duration_tc": p.length_timecode(c.duration),
                })
            };
            json!({
                "boring": long.into_iter().map(item).collect::<Vec<_>>(),
                "jump": short.into_iter().map(item).collect::<Vec<_>>(),
            })
        }
        Request::AnalyzeSilence {
            media,
            clips,
            detect,
            threshold_db,
            speech_threshold,
            min_speech,
            min,
            download,
        } => {
            let least = match (min, *detect) {
                (Some(t), _) => length(p, t)?.max(1),
                (None, Detect::Level) => analysis::SILENCE_MIN,
                (None, Detect::Speech) => {
                    length(p, &TimeSpec::Seconds(analysis::SPEECH_MIN))?.max(1)
                }
            };
            let settings = SilenceSettings {
                threshold_db: *threshold_db,
                pre_head: 0,
                post_tail: 0,
                min: least,
            };
            let speech = speech_settings(p, *detect, *speech_threshold, min_speech)?;
            let mut out = Vec::new();
            for target in targets(p, media, clips, playhead, true)? {
                let ranges = silent_parts(p, env, &target, &settings, speech.as_ref(), *download)?;
                out.push(target.json(p, json!({ "ranges": target.ranges(p, &ranges) })));
            }
            json!(out)
        }
        Request::AnalyzeScenes {
            media,
            clips,
            threshold,
        } => {
            let mut out = Vec::new();
            for target in targets(p, media, clips, playhead, false)? {
                let cuts: Vec<Value> = scene_cuts(p, env, &target, *threshold)?
                    .into_iter()
                    .map(|(f, score)| json!({ "frame": f, "tc": target.tc(p, f), "score": score }))
                    .collect();
                out.push(target.json(p, json!({ "cuts": cuts })));
            }
            json!(out)
        }
        Request::AnalyzeBlack {
            media,
            clips,
            share,
            min,
        } => {
            let min = length(p, min)?.max(1);
            let mut out = Vec::new();
            for target in targets(p, media, clips, playhead, false)? {
                let m = target.media(p)?;
                let stats = env.picture_stats(m)?;
                let ranges = analysis::joined(&target.spans(p)?, |span| {
                    analysis::black_parts(span, &stats, *share, min)
                });
                out.push(target.json(p, json!({ "ranges": target.ranges(p, &ranges) })));
            }
            json!(out)
        }
        Request::AnalyzeLoudness { range } => {
            let (a, b) = measured_range(p, playhead, range.as_ref())?;
            let mut plan = crate::render::flatten(p, a, b)?;
            crate::duck::hear_with(&mut plan, p, env, false)?;
            let l = env.loudness(&plan)?;
            json!({
                "integrated": finite(l.integrated), "range": l.range,
                "momentary_max": finite(l.momentary_max), "short_max": finite(l.short_max),
                "true_peak": finite(l.true_peak), "sample_peak": finite(l.sample_peak),
                "from": a, "to": b, "from_tc": tc(a), "to_tc": tc(b),
            })
        }
        Request::AnalyzeDucking { track, range, duck } => {
            let (a, b) = measured_range(p, playhead, range.as_ref())?;
            let d = crate::duck::patched(p, track, &duck.clone().unwrap_or_default())?;
            let g = crate::duck::graph(p, track, &d, (a, b), env)?;
            json!({
                "track": track, "from": a, "to": b, "from_tc": tc(a), "to_tc": tc(b),
                "per_second": crate::duck::GRAPH_POINTS_PER_SECOND,
                "duck": d.shown(), "source_db": g.source_db, "duck_db": g.duck_db,
            })
        }
        Request::Schema { .. }
        | Request::Doctor {}
        | Request::ExportPlan(_)
        | Request::ExportStart(_)
        | Request::RenderStart { .. }
        | Request::FrameRender { .. }
        | Request::FrameScope { .. }
        | Request::StoryboardRender { .. }
        | Request::PresetsList {}
        | Request::PresetsGet { .. }
        | Request::PresetsSave { .. }
        | Request::PresetsDelete { .. }
        | Request::LooksList { .. }
        | Request::LooksSave { .. }
        | Request::LooksDelete { .. }
        | Request::DynamicsPresetsList {}
        | Request::DynamicsPresetsSave { track: None, .. }
        | Request::DynamicsPresetsDelete { .. }
        | Request::LutsList {}
        | Request::PluginsList { .. }
        | Request::PluginsParams { .. }
        | Request::PluginsRescan { .. }
        | Request::EncodersList { .. }
        | Request::DecodersList {}
        | Request::ViewerGuides { .. }
        | Request::ViewerScopes { .. }
        | Request::VoicesList {}
        | Request::VoicesRename { .. }
        | Request::VoicesRemove { .. } => {
            return Err(Error::internal(format!(
                "{} is answered by the session, not the editor",
                request.method()
            )));
        }
        Request::DynamicsPresetsSave {
            name,
            track: Some(target),
            dynamics,
            overwrite,
        } => {
            if dynamics.is_some() {
                return Err(Error::usage(
                    "dynamics.presets.save takes `track` or `dynamics`, not both",
                ));
            }
            let current = if let Some(b) = p.bus(target) {
                b.dynamics.clone().unwrap_or_else(crate::dynamics::first)
            } else {
                let t = p
                    .track(target)
                    .ok_or_else(|| Error::not_found(format!("no track or bus {target}")))?;
                if !t.has_sound() {
                    return Err(Error::invalid(format!(
                        "{target} is a video track: it has no Dynamics"
                    )));
                }
                t.dynamics.clone().unwrap_or_else(crate::dynamics::first)
            };
            let (preset, path) = crate::dynamics::save_user_preset(
                &crate::dynamics::presets_dir(),
                name,
                &current,
                *overwrite,
                dry_run,
            )?;
            json!({ "preset": preset, "path": path })
        }
        Request::VoicesSave {
            person,
            media,
            stream,
            speaker,
            start,
            end,
            voice,
            name,
            color,
            download,
        } => {
            let color_checked = match color.as_deref().map(str::trim) {
                None => None,
                Some("") => Some(String::new()),
                Some(c) => {
                    Some(ops::subtitles::checked_color(Some(c), "voice's")?.unwrap_or_default())
                }
            };
            let (sample, fallback_name, fallback_color) = match (person, media) {
                (Some(who), None) => {
                    let key = p.speakers.key_for(who);
                    if key.is_empty() {
                        return Err(Error::usage("person: name a person from speakers.list"));
                    }
                    let mut sigs: Vec<(f64, Vec<f32>)> = Vec::new();
                    let mut sources: Vec<String> = Vec::new();
                    for m in &p.media {
                        for a in &m.info.audio {
                            let Some(chosen) = transcripts::read(env, m, a.index)? else {
                                continue;
                            };
                            let speech = &chosen.speech;
                            let Some(run) = &speech.speakers else {
                                continue;
                            };
                            let mut matching = Vec::new();
                            for n in 1..=transcript::speaker_count(&speech.said) {
                                let v = crate::speakers::voice(&m.id, a.index, n);
                                let resolved = p
                                    .speakers
                                    .links
                                    .get(&v)
                                    .cloned()
                                    .unwrap_or_else(|| crate::speakers::heard_person(run, n));
                                if resolved == key {
                                    matching.push(n);
                                }
                            }
                            if matching.is_empty() {
                                continue;
                            }
                            let extracted =
                                signatures_of_speech(p, env, m, a.index, speech, *download)?;
                            for n in matching {
                                if let Some(sig) = extracted.get(&n) {
                                    sigs.push((sig.secs, sig.vector.clone()));
                                    if !sources.contains(&m.name) {
                                        sources.push(m.name.clone());
                                    }
                                }
                            }
                        }
                    }
                    let items: Vec<(f64, &[f32])> =
                        sigs.iter().map(|(s, v)| (*s, v.as_slice())).collect();
                    let Some(vector) = crate::voices::centroid(&items) else {
                        return Err(Error::invalid(format!(
                            "no clean speech found for {} to make a voice signature",
                            p.speakers.name(&key)
                        )));
                    };
                    let secs: f64 = sigs.iter().map(|(s, _)| *s).sum();
                    (
                        crate::voices::VoiceSample {
                            secs,
                            vector,
                            source: (!sources.is_empty()).then(|| sources.join(", ")),
                        },
                        p.speakers.names.get(&key).cloned(),
                        p.speakers.colors.get(&key).cloned(),
                    )
                }
                (None, Some(id)) => {
                    let m = pool_item(p, id)?;
                    if *stream as usize >= m.info.audio.len() {
                        return Err(Error::invalid(format!(
                            "{id} has {} sound stream(s), counted from 0",
                            m.info.audio.len()
                        )));
                    }
                    let sample = match (speaker, start, end) {
                        (Some(n), None, None) => {
                            let chosen = transcripts::read(env, m, *stream)?.ok_or_else(|| {
                                Error::invalid(format!(
                                    "{id} has no transcript: transcribe it first"
                                ))
                            })?;
                            let extracted = signatures_of_speech(
                                p,
                                env,
                                m,
                                *stream,
                                &chosen.speech,
                                *download,
                            )?;
                            let sig = extracted.get(n).ok_or_else(|| {
                                Error::invalid(format!(
                                    "no clean speech found for speaker {n} in {id}"
                                ))
                            })?;
                            crate::voices::VoiceSample {
                                secs: sig.secs,
                                vector: sig.vector.clone(),
                                source: Some(m.name.clone()),
                            }
                        }
                        (None, Some(a), Some(b)) => {
                            let plan = media_sound_plan(p, m, *stream, 1)?;
                            let sig =
                                env.voice_span_signature(m, *stream, &plan, *a, *b, *download)?;
                            crate::voices::VoiceSample {
                                secs: sig.secs,
                                vector: sig.vector,
                                source: Some(m.name.clone()),
                            }
                        }
                        _ => {
                            return Err(Error::usage(
                                "with media, give either speaker or both start and end",
                            ));
                        }
                    };
                    (sample, None, None)
                }
                _ => {
                    return Err(Error::usage(
                        "give either person (from speakers.list) or media",
                    ));
                }
            };
            let chosen_name = name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or(fallback_name);
            let chosen_color = color_checked.or(fallback_color);
            let (saved, created, path) = env.save_known_voice(
                voice.as_deref(),
                chosen_name.as_deref(),
                chosen_color,
                sample,
                crate::voices::MODEL,
                dry_run,
            )?;
            json!({
                "voice": known_voice_json(&saved),
                "created": created,
                "path": path,
            })
        }
        Request::SpeakersList {} => {
            let mut people: Vec<(String, Vec<Value>, usize, usize, bool, f64)> = Vec::new();
            let mut counted_sigs: HashSet<(String, String, u32, u32)> = HashSet::new();
            for m in &p.media {
                for a in &m.info.audio {
                    let Some(chosen) = transcripts::read(env, m, a.index)? else {
                        continue;
                    };
                    let speech = &chosen.speech;
                    let Some(run) = &speech.speakers else {
                        continue;
                    };
                    for w in speech.said.iter().flat_map(|s| s.words.iter()) {
                        let Some(n) = w.speaker else { continue };
                        let at = (w.start + w.end) / 2.0;
                        let person = p.speakers.person(&m.id, a.index, run, n, at);
                        let voice = json!({ "media": m.id, "stream": a.index, "speaker": n });
                        let sig = speech.signatures.get(&n);
                        let sig_key = (person.clone(), m.id.clone(), a.index, n);
                        let add_secs = if sig.is_some() && counted_sigs.insert(sig_key) {
                            sig.map_or(0.0, |s| s.secs)
                        } else {
                            0.0
                        };
                        match people.iter_mut().find(|(k, ..)| *k == person) {
                            Some((_, voices, words, _, signed, secs)) => {
                                *words += 1;
                                if !voices.contains(&voice) {
                                    voices.push(voice);
                                }
                                if sig.is_some() {
                                    *signed = true;
                                    *secs += add_secs;
                                }
                            }
                            None => {
                                people.push((person, vec![voice], 1, 0, sig.is_some(), add_secs))
                            }
                        }
                    }
                }
            }
            for c in p.subtitles.iter().flat_map(|t| t.cues.iter()) {
                let Some(person) = &c.speaker else { continue };
                match people.iter_mut().find(|(k, ..)| k == person) {
                    Some((_, _, _, cues, _, _)) => *cues += 1,
                    None => people.push((person.clone(), Vec::new(), 0, 1, false, 0.0)),
                }
            }
            json!({
                "people": people
                    .into_iter()
                    .map(|(person, voices, words, cues, signed, secs)| json!({
                        "person": person,
                        "name": p.speakers.name(&person),
                        "color": p.speakers.colors.get(&person),
                        "known_voice": crate::voices::known_id(&person),
                        "signed": signed,
                        "speech_secs": (secs * 10.0).round() / 10.0,
                        "voices": voices,
                        "words": words,
                        "cues": cues,
                    }))
                    .collect::<Vec<_>>(),
            })
        }
        Request::MediaTranscriptsList { media, stream } => {
            let m = pool_item(p, media)?;
            let streams: Vec<u32> = match stream {
                Some(s) => vec![*s],
                None => (0..m.info.audio.len() as u32).collect(),
            };
            let mut list = Vec::new();
            for s in streams {
                let kept = env.transcripts(m, s)?;
                let main = transcripts::main(&kept, transcripts::choice(m, s))
                    .map(|k| k.key.clone())
                    .unwrap_or_default();
                list.extend(kept_json(s, &kept, &main));
            }
            json!({ "media": media, "transcripts": list })
        }
        Request::MediaTranscriptsRemove {
            media,
            stream,
            transcripts: keys,
        } => {
            let m = pool_item(p, media)?;
            let kept = env.transcripts(m, *stream)?;
            for key in keys {
                known_transcript(&kept, media, key)?;
            }
            if !dry_run {
                for key in keys {
                    env.remove_transcript(m, *stream, key)?;
                }
            }
            json!({ "media": media, "stream": stream, "removed": keys })
        }
        other => {
            return Err(Error::internal(format!(
                "{} is not a query",
                other.method()
            )));
        }
    })
}

fn measured_range(
    p: &Project,
    playhead: Option<i64>,
    range: Option<&crate::time::RangeSpec>,
) -> Result<(i64, i64)> {
    let (a, b) = match range {
        Some(r) => ctx(p, playhead).range(r)?,
        None => match (p.marks.mark_in, p.marks.mark_out) {
            (Some(a), Some(b)) => (a, b),
            _ => (0, p.end()),
        },
    };
    if b <= a {
        return Err(Error::invalid("nothing to measure: the range is empty"));
    }
    Ok((a, b))
}

fn finite(db: f64) -> Value {
    if db.is_finite() {
        json!(db)
    } else {
        Value::Null
    }
}

enum Target<'a> {
    Media(&'a Media),
    Clip(&'a Clip),
}

impl Target<'_> {
    fn media<'p>(&self, p: &'p Project) -> Result<&'p Media> {
        let id = match self {
            Target::Media(m) => &m.id,
            Target::Clip(c) => &c.media,
        };
        p.media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))
    }

    fn spans(&self, p: &Project) -> Result<Vec<Span>> {
        let fps = p.fps();
        Ok(match self {
            Target::Media(m) => {
                let (_, origin) = p.media_origin(&m.id)?;
                vec![Span {
                    pace: Default::default(),
                    start: 0,
                    end: p.clip_frames(m),
                    source_in: 0,
                    origin,
                    fps: m.rate(p.settings.fps),
                }]
            }
            Target::Clip(c) => {
                let (_, origin) = p.media_origin(&c.media)?;
                Span::of_clip(c, origin, fps)
            }
        })
    }

    fn tc(&self, p: &Project, f: i64) -> String {
        match self {
            Target::Media(m) => p.clip_timecode(m, f),
            Target::Clip(_) => p.timecode(f),
        }
    }

    fn length_tc(&self, p: &Project, f: i64) -> String {
        match self {
            Target::Media(m) => p.clip_timecode(m, f),
            Target::Clip(_) => p.length_timecode(f),
        }
    }

    fn ranges(&self, p: &Project, ranges: &[(i64, i64)]) -> Vec<Value> {
        ranges
            .iter()
            .map(|&(a, b)| {
                json!({
                    "start": a, "end": b, "start_tc": self.tc(p, a), "end_tc": self.tc(p, b),
                    "duration_tc": self.length_tc(p, b - a),
                })
            })
            .collect()
    }

    fn json(&self, p: &Project, mut extra: Value) -> Value {
        match self {
            Target::Media(m) => extra["media"] = json!(m.id),
            Target::Clip(c) => {
                extra["clip"] = json!(c.id);
                let track = p
                    .tracks
                    .iter()
                    .find(|t| t.clips.iter().any(|x| x.id == c.id));
                extra["track"] = json!(track.map(|t| t.id.clone()));
            }
        }
        extra
    }
}

fn targets<'a>(
    p: &'a Project,
    media: &Option<String>,
    clips: &Option<OneOrMany<ClipRef>>,
    playhead: Option<i64>,
    audio: bool,
) -> Result<Vec<Target<'a>>> {
    match (media, clips) {
        (Some(_), Some(_)) => Err(Error::usage("give `media` or `clips`, not both")),
        (Some(id), None) => {
            let m = p
                .pooled(id)
                .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            Ok(vec![Target::Media(m)])
        }
        (None, Some(refs)) => {
            let ids = resolve_clips(p, &refs.to_vec(), playhead)?;
            match audio {
                true => ops::linked::sounds(p, &ids),
                false => ids,
            }
        }
        .iter()
        .map(|id| {
            let c = p.clip(id).expect("resolved");
            if c.is_block() {
                return Err(Error::invalid(format!(
                    "{id} is a block from another editor: it has no media"
                )));
            }
            Ok(Target::Clip(c))
        })
        .collect(),
        (None, None) => Ok(p
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| !c.is_block())
            .filter(|c| if audio { c.audio.is_some() } else { c.video })
            .map(Target::Clip)
            .collect()),
    }
}

fn silence_settings(
    p: &Project,
    detect: Detect,
    threshold_db: f64,
    pre_head: Option<&TimeSpec>,
    post_tail: Option<&TimeSpec>,
    min: Option<&TimeSpec>,
) -> Result<SilenceSettings> {
    let frames = |t: Option<&TimeSpec>| t.map(|t| length(p, t)).transpose();
    let (pre, post, least) = (frames(pre_head)?, frames(post_tail)?, frames(min)?);
    if detect == Detect::Speech {
        let margin = length(p, &TimeSpec::Seconds(analysis::SPEECH_MARGIN))?;
        let usual = length(p, &TimeSpec::Seconds(analysis::SPEECH_MIN))?;
        return Ok(SilenceSettings {
            threshold_db,
            pre_head: pre.unwrap_or(margin).max(0),
            post_tail: post.unwrap_or(margin).max(0),
            min: least.unwrap_or(usual).max(1),
        });
    }
    let (levels, margins, mins) = (
        analysis::SILENCE_LEVELS,
        analysis::SILENCE_MARGINS,
        analysis::SILENCE_MINS,
    );
    if !levels.contains(&threshold_db) {
        return Err(Error::invalid(format!(
            "threshold {threshold_db} dB is outside {}..{} dB",
            levels.start(),
            levels.end()
        )));
    }
    for (name, v) in [("pre head", pre), ("post tail", post)] {
        if let Some(v) = v.filter(|v| !margins.contains(v)) {
            return Err(Error::invalid(format!(
                "{name} {v} frames is outside {}..{} frames",
                margins.start(),
                margins.end()
            )));
        }
    }
    if let Some(v) = least.filter(|v| !mins.contains(v)) {
        return Err(Error::invalid(format!(
            "minimum {v} frames is outside {}..{} frames",
            mins.start(),
            mins.end()
        )));
    }
    Ok(SilenceSettings {
        threshold_db,
        pre_head: pre.unwrap_or(0),
        post_tail: post.unwrap_or(0),
        min: least.unwrap_or(analysis::SILENCE_MIN),
    })
}

fn speech_settings(
    p: &Project,
    detect: Detect,
    threshold: f64,
    min_speech: &TimeSpec,
) -> Result<Option<SpeechSettings>> {
    if detect == Detect::Level {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&threshold) {
        return Err(Error::usage("speech_threshold: a probability, 0 to 1"));
    }
    Ok(Some(SpeechSettings {
        threshold,
        min_speech: length(p, min_speech)?.max(0),
    }))
}

fn given_parts(
    p: &Project,
    given: &[ClipPart],
    ids: &[String],
    playhead: Option<i64>,
) -> Result<Vec<ops::ClipSpans>> {
    let mut cuts = Vec::new();
    for g in given {
        let id = resolve_clip(p, &g.clip, playhead)?;
        if !ids.contains(&id) {
            return Err(Error::usage(format!("{id} isn't one of `clips`")));
        }
        let (a, b) = (
            resolve(p, &g.start, playhead)?,
            resolve(p, &g.end, playhead)?,
        );
        let c = p.clip(&id).expect("resolved");
        if a >= b || a < c.start || b > c.end() {
            return Err(Error::usage(format!(
                "{a}..{b} isn't inside {id} ({}..{})",
                c.start,
                c.end()
            )));
        }
        cuts.push((id, a, b));
    }
    let mut parts: Vec<ops::ClipSpans> = Vec::new();
    for id in ids {
        let mut spans: Vec<(i64, i64)> = cuts
            .iter()
            .filter(|c| &c.0 == id)
            .map(|c| (c.1, c.2))
            .collect();
        if spans.is_empty() || parts.iter().any(|(x, _)| x == id) {
            continue;
        }
        spans.sort_unstable();
        if let Some(w) = spans.windows(2).find(|w| w[1].0 < w[0].1) {
            return Err(Error::usage(format!(
                "{}..{} and {}..{} of {id} overlap",
                w[0].0, w[0].1, w[1].0, w[1].1
            )));
        }
        parts.push((id.clone(), spans));
    }
    Ok(parts)
}

fn silent_parts(
    p: &Project,
    env: &dyn Env,
    target: &Target<'_>,
    settings: &SilenceSettings,
    speech: Option<&SpeechSettings>,
    download: bool,
) -> Result<Vec<(i64, i64)>> {
    let m = target.media(p)?;
    let (_, origin) = p.media_origin(&m.id)?;
    let fps = p.fps().as_f64();
    let (stream, gain) = match target {
        Target::Media(_) => (0, crate::keyframes::Gain::flat(0.0)),
        Target::Clip(c) => match &c.audio {
            Some(a) => (
                a.stream,
                crate::keyframes::Gain::of(a, 0.0, origin + c.phase / fps, fps),
            ),
            None => {
                return Err(Error::invalid(format!(
                    "{} has no sound to find silence in",
                    c.id
                )));
            }
        },
    };
    if m.info.audio.is_empty() {
        return Err(Error::invalid(format!("{} has no sound", m.id)));
    }
    let spans = target.spans(p)?;
    Ok(match speech {
        Some(speech) => {
            let va = env.voice_activity(m, stream, download)?;
            analysis::joined(&spans, |span| {
                analysis::non_speech_parts(span, &va, settings, speech)
            })
        }
        None => {
            let levels = env.audio_levels(m, stream)?;
            analysis::joined(&spans, |span| {
                let gain = match target {
                    Target::Clip(c) => {
                        gain.retimed(&span.pace, span.source_in, c.content_at(span.start))
                    }
                    Target::Media(_) => gain,
                };
                analysis::silent_parts(span, &levels, &gain, settings)
            })
        }
    })
}

fn heard_speech(
    p: &Project,
    env: &dyn Env,
    heard: &[String],
    download: bool,
) -> Result<Vec<(f64, f64)>> {
    let fps = p.fps();
    let f = fps.as_f64();
    let frames = |secs: f64| (secs * f).round() as i64;
    let settings = SilenceSettings {
        threshold_db: 0.0,
        pre_head: 0,
        post_tail: 0,
        min: frames(retime::SHORTEST_PAUSE).max(1),
    };
    let speech = SpeechSettings {
        threshold: retime::SPEECH,
        min_speech: frames(retime::SHORTEST_SPEECH),
    };
    let mut found = Vec::new();
    for c in p
        .tracks
        .iter()
        .filter(|t| heard.contains(&t.id))
        .flat_map(|t| &t.clips)
    {
        let Some(a) = c.audio.as_ref().filter(|a| !a.muted) else {
            continue;
        };
        let Some(m) = p.media(&c.media).filter(|m| !m.info.audio.is_empty()) else {
            continue;
        };
        if c.is_block() || c.is_frozen() {
            continue;
        }
        let (_, origin) = p.media_origin(&c.media)?;
        let spans = Span::of_clip(c, origin, fps);
        let va = env.voice_activity(m, a.stream, download)?;
        let mut at = c.start;
        let quiet = analysis::joined(&spans, |span| {
            if span.pace.speed() == 0.0 {
                return vec![(span.start, span.end)];
            }
            analysis::non_speech_parts(span, &va, &settings, &speech)
        });
        for (x, y) in quiet.into_iter().chain([(c.end(), c.end())]) {
            if x > at {
                found.push((at as f64 / f, x as f64 / f));
            }
            at = at.max(y);
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (a, b) in found {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    Ok(merged)
}

struct Retime<'a> {
    track: Option<&'a str>,
    tracks: Option<&'a [String]>,
    words: bool,
    hear: Option<HearFrom>,
    language: Option<&'a String>,
    max_offset: Option<&'a TimeSpec>,
    download: bool,
    find: Option<FindSpeech>,
    sound_db: Option<f64>,
}

fn signed(secs: f64) -> String {
    format!("{secs:+.2} s")
}

fn unheard(track: &str, why: retime::Unlined) -> String {
    match why {
        retime::Unlined::Silent => {
            format!("no speech was heard on the timeline to line {track}'s cues up with")
        }
        retime::Unlined::Throughout => format!(
            "the timeline's speech runs from its start to its end, without a pause to line \
             {track}'s cues up with"
        ),
    }
}

fn unclear(track: &str, lined: &retime::Lined, matched: Option<usize>) -> Error {
    let words = match matched {
        Some(n) => format!(
            "; only {n} cue(s) matched the words heard, {} needed",
            retime::MIN_ANCHORS
        ),
        None => "; `words` may match them by their words".into(),
    };
    Error::invalid(match lined {
        Err(retime::Unlined::Silent) if matched.is_none() => {
            unheard(track, retime::Unlined::Silent)
        }
        Err(why) => format!("{}. Nothing moved{words}", unheard(track, *why)),
        Ok(l) => format!(
            "the speech doesn't line up clearly with {track}'s cues: the best offset, {}, scores \
             {:.3}, and the next best, {}, {:.3}: {} times as high, where {} is needed. Nothing \
             moved{words}",
            signed(l.offset),
            l.peak,
            signed(l.rival_offset),
            l.rival,
            l.clarity.map_or("more".into(), |c| format!("{c:.2}")),
            retime::CLEAR
        ),
    })
}

fn time_words(
    p: &mut Project,
    ti: usize,
    which: &[usize],
    said: &[transcript::Said],
    a: i64,
) -> (usize, usize, Vec<String>) {
    let fps = p.fps().as_f64();
    let texts: Vec<Vec<String>> = which
        .iter()
        .map(|&ci| crate::subtitles::words(&p.subtitles[ti].cues[ci].text))
        .collect();
    let known = retime::word_starts(&texts, &retime::spoken(said));
    let (mut total, mut matched, mut unmatched) = (0, 0, Vec::new());
    for ((&ci, words), known) in which.iter().zip(&texts).zip(known) {
        let c = &p.subtitles[ti].cues[ci];
        let hits = known.iter().flatten().count();
        total += words.len();
        matched += hits;
        if hits == 0 && !words.is_empty() {
            unmatched.push(c.id.clone());
        }
        let span = ((c.start - a) as f64 / fps, (c.end() - a) as f64 / fps);
        let weights: Vec<f64> = words
            .iter()
            .map(|w| w.chars().count() as f64 + 1.0)
            .collect();
        let starts = crate::subtitles::fill_times(&known, &weights, span.0, span.1)
            .into_iter()
            .map(|t| a + (t * fps).round() as i64 - c.start)
            .collect();
        ops::subtitles::set_words(p, ti, ci, starts);
    }
    (total, matched, unmatched)
}

fn time_from_kept(p: &mut Project, env: &dyn Env, id: &str) -> Result<()> {
    let Some((ti, ci)) = p.find_cue(id) else {
        return Ok(());
    };
    let (a, b) = {
        let c = &p.subtitles[ti].cues[ci];
        (c.start, c.end())
    };
    let heard = heard_tracks(p, None)?;
    let asked = parakeet_asked(None, false, None, None);
    let Ok((speech, _, _)) = clip_speech(p, env, (a, b), &heard, &asked, Reuse::Made, None) else {
        return Ok(());
    };
    if !speech.said.is_empty() {
        time_words(p, ti, &[ci], &speech.said, a);
    }
    Ok(())
}

fn rounded(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn errors_json(e: Option<retime::Errors>) -> Value {
    e.map_or(Value::Null, |e| {
        json!({
            "median": rounded(e.median),
            "p90": rounded(e.p90),
            "within": rounded(e.within),
        })
    })
}

fn plan_json(plan: &retime::Plan, cues: &[(f64, f64)]) -> Value {
    let counts = plan.counts(cues);
    json!({
        "kind": plan.kind,
        "speed": plan.speed,
        "ratio": plan.ratio,
        "offset": (plan.sections.len() == 1).then(|| rounded(plan.sections[0].offset)),
        "sections": plan.sections.iter().zip(counts).map(|(s, n)| json!({
            "from": rounded(s.from),
            "offset": rounded(s.offset),
            "cues": n,
        })).collect::<Vec<_>>(),
        "snapped": plan.snapped.len(),
    })
}

fn retime_subtitles(p: &mut Project, env: &dyn Env, r: &Retime<'_>) -> Result<Value> {
    let ti = match r.track {
        Some(id) => p
            .subtitle_index(id)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?,
        None => ops::subtitles::shown(p)?,
    };
    ops::subtitles::unlocked(p, ti)?;
    let fps = p.fps().as_f64();
    let id = p.subtitles[ti].id.clone();
    let cues: Vec<(f64, f64)> = p.subtitles[ti]
        .cues
        .iter()
        .map(|c| (c.start as f64 / fps, c.end() as f64 / fps))
        .collect();
    if cues.is_empty() {
        return Err(Error::invalid(format!("{id} has no cues to re-time")));
    }
    let max = match r.max_offset {
        Some(t) => length(p, t)? as f64 / fps,
        None => retime::MAX_OFFSET,
    };
    if max <= 0.0 {
        return Err(Error::usage("max_offset: longer than 0"));
    }
    let heard = heard_tracks(p, r.tracks)?;
    let speech = heard_speech(p, env, &heard, r.download)?;
    let lined = retime::line_up(&speech, (0.0, p.end() as f64 / fps), &cues, max);
    let clear = lined.ok().filter(|l| l.clear);
    let mut warnings = Vec::new();
    let mut words = Value::Null;
    let mut chosen_errors = None;
    let plan = if r.words {
        let asked = parakeet_asked(r.language.cloned(), r.download, r.find, r.sound_db);
        let (heard, media, _) = hear_speech(p, env, (0, p.end()), &heard, &asked, r.hear)?;
        warnings.extend(heard.warnings.iter().cloned());
        let texts: Vec<String> = p.subtitles[ti]
            .cues
            .iter()
            .map(|c| crate::subtitles::plain(&c.text))
            .collect();
        let anchors = retime::anchors(&texts, &retime::spoken(&heard.said));
        let levels = retime::levels(&cues, &anchors);
        let matched: HashSet<usize> = anchors.iter().map(|a| a.cue).collect();
        let checked = lined
            .ok()
            .and_then(|l| retime::errors(&retime::Plan::lined(&l, &cues), &cues, &anchors));
        let enough = anchors.len() >= retime::MIN_ANCHORS;
        let chosen = levels
            .iter()
            .position(|l| l.fits)
            .unwrap_or(levels.len().saturating_sub(1));
        words = json!({
            "media": media,
            "model": heard.model,
            "device": device_json(&heard),
            "language": heard.language,
            "matched": anchors.len(),
            "unmatched": p.subtitles[ti].cues.iter().enumerate()
                .filter(|(i, _)| !matched.contains(i))
                .map(|(_, c)| c.id.clone())
                .collect::<Vec<_>>(),
            "speech_errors": errors_json(checked),
            "levels": levels.iter().map(|l| {
                let mut v = plan_json(&l.plan, &cues);
                v["errors"] = errors_json(Some(l.errors));
                v["fits"] = json!(l.fits);
                v
            }).collect::<Vec<_>>(),
        });
        match (enough, clear) {
            (true, _) => {
                if let Err(why) = lined {
                    warnings.push(format!(
                        "{}: the words alone placed them",
                        unheard(&id, why)
                    ));
                }
                chosen_errors = Some(levels[chosen].errors);
                levels[chosen].plan.clone()
            }
            (false, Some(l)) => {
                warnings.push(format!(
                    "only {} cue(s) matched the words heard, too few to check the speech's offset",
                    anchors.len()
                ));
                retime::Plan::lined(&l, &cues)
            }
            (false, None) => return Err(unclear(&id, &lined, Some(anchors.len()))),
        }
    } else {
        match clear {
            Some(l) => retime::Plan::lined(&l, &cues),
            None => return Err(unclear(&id, &lined, None)),
        }
    };
    let old: Vec<(String, i64, i64, Vec<i64>)> = p.subtitles[ti]
        .cues
        .iter()
        .map(|c| (c.id.clone(), c.start, c.end(), c.times()))
        .collect();
    let (mut moved, mut cut, mut removed) = (0, 0, Vec::new());
    for (i, (cue, s0, e0, words)) in old.into_iter().enumerate() {
        let (s, e) = plan.map(i, cues[i]);
        let (s, e) = ((s * fps).round() as i64, (e * fps).round() as i64);
        if e <= 0 {
            removed.push(cue);
            continue;
        }
        if s < 0 {
            cut += 1;
        }
        let s = s.max(0);
        let e = e.max(s + 1);
        if (s, e) != (s0, e0) {
            let words = ops::subtitles::scaled_words(&words, e0 - s0, e - s);
            ops::subtitles::set_cue(p, &cue, None, Some(s), Some(e), None, Some(words))?;
            moved += 1;
        }
    }
    if !removed.is_empty() {
        warnings.push(format!(
            "{} cue(s) would end before the timeline starts, removed",
            removed.len()
        ));
        ops::subtitles::remove_cues(p, &removed)?;
    }
    if cut > 0 {
        warnings.push(format!(
            "{cut} cue(s) would start before the timeline starts, cut to its start"
        ));
    }
    let mut correction = plan_json(&plan, &cues);
    correction["errors"] = errors_json(chosen_errors);
    Ok(json!({
        "track": id,
        "cues": cues.len(),
        "heard": sounding(p, &heard),
        "speech": lined.ok().map(|l| json!({
            "offset": rounded(l.offset),
            "speed": l.speed,
            "ratio": l.ratio,
            "peak": rounded(l.peak),
            "rival": rounded(l.rival),
            "rival_offset": rounded(l.rival_offset),
            "clarity": l.clarity.map(rounded),
            "clear": l.clear,
            "needed": retime::CLEAR,
        })),
        "words": words,
        "correction": correction,
        "moved": moved,
        "removed": removed,
        "warnings": warnings,
    }))
}

fn scene_cuts(
    p: &Project,
    env: &dyn Env,
    target: &Target<'_>,
    threshold: f64,
) -> Result<Vec<(i64, f32)>> {
    let m = target.media(p)?;
    if m.info.video.is_none() || matches!(target, Target::Clip(c) if !c.video) {
        return Err(Error::invalid(format!(
            "{} has no picture to find shots in",
            match target {
                Target::Media(m) => &m.id,
                Target::Clip(c) => &c.id,
            }
        )));
    }
    let stats = env.picture_stats(m)?;
    Ok((target.spans(p)?.iter())
        .flat_map(|span| analysis::scene_cuts(span, &stats, threshold))
        .collect())
}

fn media_json(p: &Project, m: &Media, env: &dyn Env, proxies: &Path) -> Value {
    let frames = p.clip_frames(m);
    let mut v = json!({
        "id": m.id,
        "name": m.name,
        "path": m.path,
        "frames": frames,
        "duration_tc": p.clip_timecode(m, frames),
        "video": m.info.video.as_ref().map(|v| {
            let (width, height) = v.display_size();
            json!({ "width": width, "height": height, "fps": v.fps.to_string(), "codec": v.codec,
                    "rotation": v.rotation, "fields": v.fields,
                    "hdr": m.video_as_read().and_then(|r| r.hdr) })
        }),
        "audio_streams": m.info.audio.len(),
    });
    if let Some(s) = &m.subtitles {
        v["subtitles"] = json!(s);
    }
    if !env.present(m) {
        v["missing"] = json!(true);
    }
    if !m.marks.is_empty() {
        v["marks"] = json!(m.marks);
    }
    if !m.bin.is_empty() {
        v["bin"] = json!(m.bin);
    }
    if let Some(x) = &m.matte {
        v["matte"] = json!(x);
    }
    if let Some(c) = &m.color {
        v["color"] = json!(c);
    }
    if !m.flags.is_empty() {
        v["flags"] = json!(m.flags);
    }
    if let Some(c) = &m.camera {
        v["camera"] = json!(c);
    }
    for (key, value) in [
        ("created", &m.created),
        ("scene", &m.scene),
        ("shot", &m.shot),
        ("take", &m.take),
        ("comment", &m.comment),
    ] {
        if let Some(value) = value {
            v[key] = json!(value);
        }
    }
    if let Some(g) = p.group_of(&m.id) {
        v["group"] = json!(g.id);
    }
    if !m.color_space.is_tagged() {
        v["color_space"] = json!(m.color_space);
    }
    if let Some(l) = &m.input_lut {
        v["input_lut"] = json!(l);
    }
    if !m.alpha_mode.is_straight() {
        v["alpha_mode"] = json!(m.alpha_mode);
    }
    if !m.upscale.is_off() {
        v["upscale"] = json!(m.upscale);
    }
    if m.is_still() {
        v["still"] = json!(true);
        v["video"]["fps"] = Value::Null;
    }
    if let Some(s) = &m.sequence {
        v["sequence"] = json!({
            "pattern": s.pattern, "first": s.first, "count": s.count,
        });
    }
    if let Some(px) = &m.proxy {
        let path = px.path_in(proxies);
        v["proxy"] = json!({
            "file": px.file,
            "path": path,
            "width": px.width,
            "height": px.height,
            "codec": px.codec,
            "stale": m.fresh_proxy().is_none(),
        });
        if !env.proxy_present(&path) {
            v["proxy"]["missing"] = json!(true);
        }
    }
    if let Some(tc) = m.info.timecode {
        let fps = match &m.info.video {
            Some(v) if v.fps == tc.rate => v.fps,
            _ => p.fps(),
        };
        let frames = m.timecode_at(fps).round() as i64;
        v["timecode"] = json!(format_timecode(frames, fps, 0, tc.drop_frame));
    }
    if let Some(s) = m.subclip {
        v["subclip"] = json!(s);
    }
    if !m.markers.is_empty() {
        v["markers"] = json!(m.markers);
    }
    let kept: Vec<Value> = (0..m.info.audio.len() as u32)
        .flat_map(|s| {
            let kept = env.transcripts(m, s).unwrap_or_default();
            let main = transcripts::main(&kept, transcripts::choice(m, s))
                .map(|k| k.key.clone())
                .unwrap_or_default();
            kept_json(s, &kept, &main)
        })
        .collect();
    if !kept.is_empty() {
        v["transcripts"] = json!(kept);
    }
    if !m.words.is_empty() {
        v["words"] = json!(m.words);
    }
    if !m.left_out.is_empty() {
        v["left_out"] = json!(m.left_out);
    }
    v
}

pub fn clip_json(p: &Project, c: &Clip, media: Option<&Media>, track: &str) -> Value {
    let mut v = json!({
        "type": "clip",
        "id": c.id,
        "track": track,
        "media": c.media,
        "name": p.clip_name(c),
        "start": c.start,
        "end": c.end(),
        "duration": c.duration,
        "start_tc": p.timecode(c.start),
        "end_tc": p.timecode(c.end()),
        "source_in": c.source_in,
        "source_out": c.source_at(c.end()),
        "source_in_tc": p.length_timecode(c.source_in),
        "enabled": c.enabled,
    });
    if let Some(link) = c.link {
        v["link"] = json!(link);
    }
    if let Some(sync) = ops::linked::offset(p, c) {
        v["sync"] = json!(sync);
    }
    if let Some(color) = c.shown_color(media) {
        v["color"] = json!(color);
    }
    if let Some(g) = &c.generator {
        v["generator"] = crate::generators::shown(g);
    }
    if c.adjustment {
        v["adjustment"] = json!(true);
    }
    if let Some(t) = &c.title {
        v["title"] = json!(t);
    }
    if let Some(k) = p.clip_compound(c) {
        v["compound"] = json!(otio::compound_kind(p, k));
    }
    if let Some(n) = c.angle {
        v["angle"] = json!(n);
    }
    if let Some(speed) = &c.speed {
        v["speed"] = speed
            .scalar()
            .map_or_else(|| json!(speed.label()), |x| json!(x));
    }
    if let Some(e) = &c.effects {
        v["effects"] = json!(e.names());
    }
    if let Some(a) = &c.audio {
        v["audio"] = json!({ "stream": a.stream, "gain_db": a.gain_db, "muted": a.muted });
        if !a.channels.is_empty() {
            v["audio"]["channels"] = json!(a.channels);
        }
        if let Some(e) = &a.effects {
            v["audio"]["effects"] = json!(e.names());
        }
    }
    let mut keyed: Vec<&str> = Vec::new();
    if c.audio.as_ref().is_some_and(|a| a.is_keyed()) {
        keyed.push("volume");
    }
    if c.audio.as_ref().is_some_and(|a| a.is_pan_keyed()) {
        keyed.push("pan");
    }
    if let Some(picture) = &c.picture {
        keyed.extend(picture.keyed_names());
    }
    if let Some(t) = &c.title {
        keyed.extend(t.as_picture().keyed_names());
        for name in t.upper_view().as_picture().keyed_names() {
            if !keyed.contains(&name) {
                keyed.push(name);
            }
        }
    }
    if !keyed.is_empty() {
        v["keyframes"] = json!(keyed);
    }
    v
}

fn timeline_json(p: &Project, a: i64, b: i64) -> Value {
    let fps = p.fps();
    let pool = p.pool();
    let tracks: Vec<Value> = p
        .tracks
        .iter()
        .map(|t| {
            let mut items = Vec::new();
            let mut at = 0;
            for c in &t.clips {
                if c.start > at && c.start > a && at < b {
                    let (gs, ge) = (at.max(a), c.start.min(b));
                    items.push(json!({ "type": "gap", "start": gs, "end": ge, "duration": ge - gs,
                        "start_tc": p.timecode(gs), "end_tc": p.timecode(ge) }));
                }
                if c.end() > a && c.start < b {
                    items.push(clip_json(p, c, pool.get(c.media.as_str()).copied(), &t.id));
                }
                at = c.end();
            }
            let mut v = json!({ "id": t.id, "kind": t.kind, "locked": t.locked, "muted": t.muted });
            v["items"] = Value::Array(items);
            if t.solo {
                v["solo"] = json!(true);
            }
            if t.solo_safe {
                v["solo_safe"] = json!(true);
            }
            if t.kind == crate::model::TrackKind::Audio && !t.format.is_stereo() {
                v["format"] = json!(t.format);
            }
            if t.volume_db != 0.0 {
                v["volume_db"] = json!(t.volume_db);
            }
            if t.pan != 0.0 {
                v["pan"] = json!(t.pan);
            }
            if !t.pan_on {
                v["pan_on"] = json!(false);
            }
            if !t.inserts.is_empty() {
                v["inserts"] = json!(t.inserts);
            }
            if !t.effects_in {
                v["effects_in"] = json!(false);
            }
            if t.kind == crate::model::TrackKind::Audio && !t.effects_order.is_default() {
                v["effects_order"] = json!(t.effects_order);
            }
            if t.kind == crate::model::TrackKind::Audio && t.trim_db != 0.0 {
                v["trim_db"] = json!(t.trim_db);
            }
            if t.kind == crate::model::TrackKind::Audio && t.polarity {
                v["polarity"] = json!(true);
            }
            if t.automation_armed {
                v["automation_armed"] = json!(true);
            }
            if t.kind == crate::model::TrackKind::Video && !t.video_enabled {
                v["video_enabled"] = json!(false);
            }
            if let Some(n) = &t.name {
                v["name"] = json!(n);
            }
            let cuts = otio::transitions::Cuts::of(p, t);
            let transitions: Vec<Value> = t
                .transitions
                .iter()
                .filter_map(|x| {
                    let at = cuts.place(p, x)?;
                    (at >= a && at <= b).then(|| {
                        json!({ "id": x.id, "name": otio::transitions::name(x), "at": at, "before": x.before,
                            "after": x.after, "from": x.from, "to": x.to })
                    })
                })
                .collect();
            if !transitions.is_empty() {
                v["transitions"] = Value::Array(transitions);
            }
            v
        })
        .collect();
    let mut v = json!({
        "fps": fps.to_string(),
        "start": a,
        "end": b,
        "duration": p.end(),
        "duration_tc": p.timecode(p.end()),
        "marks": p.marks,
        "markers": p.markers,
    });
    v["tracks"] = Value::Array(tracks);
    if !p.compound_path.is_empty() {
        v["compound_path"] = json!(ops::compound::breadcrumbs(p));
    }
    v
}

struct MediaTranscribeParams<'a> {
    media: &'a crate::request::OneOrMany<String>,
    stream: u32,
    again: bool,
    asked: transcript::Asked,
}

fn run_media_transcribe(
    p: &Project,
    speakers_out: Option<&mut crate::model::Speakers>,
    env: &dyn Env,
    params: &MediaTranscribeParams<'_>,
) -> Result<Value> {
    let asked = &params.asked;
    if asked.model_file.is_none() && !asked.model.times_words() {
        return Err(Error::invalid(format!(
            "{} doesn't time each word, and Transcribe Audio keeps only words \
             with their times: use parakeet-ultra",
            serde_json::to_value(asked.model)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default()
        )));
    }
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for id in params.media.to_vec() {
        let m = p
            .pooled(&id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        match m.info.audio.len() {
            0 => return Err(Error::invalid(format!("{id} has no sound"))),
            n if params.stream as usize >= n => {
                return Err(Error::invalid(format!(
                    "{id} has {n} sound stream(s), counted from 0"
                )));
            }
            _ => {}
        }
        files.push(m);
    }
    let mut heard: Vec<Option<Arc<Speech>>> = files
        .iter()
        .map(|m| match params.again {
            true => Ok(None),
            false => transcripts::made(env, m, params.stream, asked),
        })
        .collect::<Result<_>>()?;
    if asked.model.paid() && asked.speakers && heard.iter().any(Option::is_none) {
        heard.iter_mut().for_each(|h| *h = None);
    }
    let missing: Vec<usize> = (0..files.len()).filter(|&i| heard[i].is_none()).collect();
    if !missing.is_empty() {
        let channels = missing
            .iter()
            .map(|&i| {
                transcript::channels_of(asked.model, asked.xai.as_ref(), files[i], params.stream)
                    .map_err(Error::invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let sent: Vec<(f64, u16)> = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| (sound_secs(files[i], params.stream), c))
            .collect();
        upload_check(asked, &sent, &file_count(missing.len()))?;
        let plans = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| media_sound_plan(p, files[i], params.stream, c))
            .collect::<Result<Vec<_>>>()?;
        let asking: Vec<_> = missing
            .iter()
            .zip(&plans)
            .map(|(&i, plan)| (files[i], params.stream, plan))
            .collect();
        for (&i, s) in missing.iter().zip(env.transcribe_files(&asking, asked)?) {
            heard[i] = Some(s);
        }
    }
    for (m, speech) in files.iter().zip(&heard) {
        let Some(speech) = speech else { continue };
        let id = &m.id;
        let mut v = transcript_json(params.stream, speech);
        v["media"] = json!(id);
        v["device"] = json!(speech.device);
        v["warnings"] = json!(speech.warnings);
        warnings.extend(speech.warnings.iter().map(|w| format!("{}: {w}", m.name)));
        for n in &speech.notes {
            if !notes.contains(n) {
                notes.push(n.clone());
            }
        }
        out.push(v);
    }
    let mut matched_known = None;
    let mut matched_clips = None;
    if asked.speakers
        && let Some(sp) = speakers_out
    {
        let targets: std::collections::BTreeSet<String> =
            files.iter().map(|m| m.id.clone()).collect();
        let opts = MatchOptions {
            target: Some(&targets),
            threshold: crate::voices::MATCH_THRESHOLD,
            known: true,
            clips: true,
            replace: false,
            download: asked.download,
        };
        match match_project_voices(p, sp, env, &opts) {
            Ok((report, _)) => {
                matched_known = Some(report.known);
                matched_clips = Some(report.matched);
            }
            Err(e) => warnings.push(format!("voice matching skipped: {}", e.message)),
        }
    }
    let mut answer = json!({ "media": out, "warnings": warnings, "notes": notes });
    if let Some(known) = matched_known {
        answer["matched_known"] = json!(known);
    }
    if let Some(clips) = matched_clips {
        answer["matched_clips"] = json!(clips);
    }
    Ok(answer)
}

struct MatchOptions<'a> {
    target: Option<&'a std::collections::BTreeSet<String>>,
    threshold: f32,
    known: bool,
    clips: bool,
    replace: bool,
    download: bool,
}

fn signatures_of_speech(
    p: &Project,
    env: &dyn Env,
    m: &Media,
    stream: u32,
    speech: &Speech,
    download: bool,
) -> Result<std::collections::BTreeMap<u32, crate::voices::Signature>> {
    if !speech.signatures.is_empty()
        && speech
            .signatures
            .values()
            .all(|s| s.model == crate::voices::MODEL)
    {
        return Ok(speech.signatures.clone());
    }
    let plan = media_sound_plan(p, m, stream, 1)?;
    env.voice_signatures(m, stream, &plan, speech, download)
}

fn match_project_voices(
    p: &Project,
    speakers: &mut crate::model::Speakers,
    env: &dyn Env,
    opts: &MatchOptions<'_>,
) -> Result<(crate::voices::MatchReport, usize)> {
    let mut clips: Vec<crate::voices::ClipVoice> = Vec::new();
    for m in &p.media {
        for a in &m.info.audio {
            let Some(chosen) = transcripts::read(env, m, a.index)? else {
                continue;
            };
            let speech = &chosen.speech;
            let Some(run) = &speech.speakers else {
                continue;
            };
            let need_compute = opts.target.is_none_or(|t| t.contains(&m.id)) || opts.clips;
            let sigs = if !speech.signatures.is_empty()
                && speech
                    .signatures
                    .values()
                    .all(|s| s.model == crate::voices::MODEL)
            {
                speech.signatures.clone()
            } else if need_compute {
                let plan = media_sound_plan(p, m, a.index, 1)?;
                env.voice_signatures(m, a.index, &plan, speech, opts.download)?
            } else {
                continue;
            };
            for (speaker, signature) in sigs {
                clips.push(crate::voices::ClipVoice {
                    media: m.id.clone(),
                    stream: a.index,
                    speaker,
                    run: run.clone(),
                    signature,
                });
            }
        }
    }
    let signed = clips.len();
    let library = if opts.known {
        env.known_voices()?
    } else {
        Default::default()
    };
    let report = crate::voices::match_speakers(
        speakers,
        &clips,
        opts.target,
        &library,
        crate::voices::MatchConfig {
            threshold: opts.threshold,
            known: opts.known,
            clips: opts.clips,
            replace: opts.replace,
        },
    );
    Ok((report, signed))
}

fn relink_cues(p: &mut Project, relinked: &[(String, String)]) -> usize {
    let mut cues = 0;
    for (old_person, new_person) in relinked {
        for t in p.subtitles.iter_mut().filter(|t| !t.locked) {
            for c in t
                .cues
                .iter_mut()
                .filter(|c| c.speaker.as_deref() == Some(old_person.as_str()))
            {
                c.speaker = Some(new_person.clone());
                cues += 1;
            }
        }
    }
    cues
}

pub fn known_voice_json(v: &crate::voices::KnownVoice) -> Value {
    json!({
        "id": v.id,
        "name": v.name,
        "color": v.color,
        "model": v.model,
        "samples": v.samples.len(),
        "secs": (v.total_secs() * 10.0).round() / 10.0,
    })
}

pub fn rate(num: i64, den: i64) -> Rational {
    Rational::new(num, den).expect("valid rate")
}

#[cfg(test)]
mod tests {
    use super::{moved_only, over};
    use crate::model::Marker;

    #[test]
    fn past_the_limit_all_but_90_percent_of_it_go() {
        assert_eq!(over((1 << 17) + 1), 13108);
    }

    #[test]
    fn a_marker_that_only_moved_changes_only_its_time() {
        let marker = |at| Marker {
            id: "k1".into(),
            at,
            duration: 1,
            name: "a".into(),
            color: "blue".into(),
            note: String::new(),
            keywords: Vec::new(),
        };
        let change = moved_only(&mut marker(10), &mut marker(25), |k| &mut k.at, "at");
        assert_eq!(
            serde_json::to_value(change).unwrap(),
            serde_json::json!({"fields": {"at": {"set": {"was": 10, "is": 25}}}})
        );
    }

    #[test]
    fn project_change_diffs_marker_and_still_and_round_trips() {
        use super::{project_change, to_json, undo_step};
        use crate::model::{
            ColorGroup, GradeNode, Project, Settings, SharedNode, Still, StillSource,
        };

        let mut base = Project::new(Settings::default());
        let tl = base.new_timeline("T1".into(), String::new());
        base.add_timeline(tl);
        base.stills.push(Still {
            id: "s1".into(),
            album: "a1".into(),
            clip: "c1".into(),
            timeline: "t1".into(),
            frame: 0,
            track: 1,
            shot: 1,
            layers: 1,
            source: StillSource {
                first: 0,
                last: 24,
                at: 0,
                origin: 0.0,
            },
            grade: None,
            timeline_grade: None,
            label: "look".into(),
            picture: "s1.exr".into(),
            timeline_mode: false,
        });
        base.shared_nodes.push(SharedNode {
            number: 1,
            node: GradeNode::corrector(None, [0.0, 0.0], [1920.0, 1080.0]).shared_part(),
        });
        base.color_groups.push(ColorGroup {
            id: "cg1".into(),
            name: "G1".into(),
            pre: None,
            post: None,
            versions: None,
        });

        let mut edited = base.clone();
        edited.markers.push(Marker {
            id: "k1".into(),
            at: 12,
            duration: 1,
            name: "m".into(),
            color: "blue".into(),
            note: String::new(),
            keywords: Vec::new(),
        });
        edited.next_id.marker += 1;
        edited.stills[0].label = "warm".into();

        let actual = project_change(&mut base, &mut edited).unwrap();
        let val = serde_json::to_value(&actual).unwrap();
        assert_eq!(
            val["fields"]["stills"]["items"]["changed"]["s1"]["fields"]["label"],
            serde_json::json!({"set": {"was": "look", "is": "warm"}})
        );
        assert!(val["fields"].get("shared_nodes").is_none());
        assert!(val["fields"].get("color_groups").is_none());

        let mut round_trip = edited.clone();
        undo_step(&mut round_trip, &actual, false).unwrap();
        assert_eq!(to_json(&round_trip), to_json(&base));
        undo_step(&mut round_trip, &actual, true).unwrap();
        assert_eq!(to_json(&round_trip), to_json(&edited));
    }

    #[test]
    fn project_set_applies_plain_options() {
        use super::project_set;
        use crate::model::{LoudnessScale, Project, Scaling, Settings};
        use crate::request::ProjectSet;
        use crate::test_support::FakeEnv;

        let mut p = Project::new(Settings::default());
        let set = ProjectSet {
            ripple_on: Some(true),
            position_lock: Some(true),
            scaling: Some(Scaling::Fill),
            loudness_scale: Some(LoudnessScale::Ebu18),
            ..Default::default()
        };
        project_set(&mut p, &set, &FakeEnv::default()).unwrap();
        assert!(p.settings.ripple_on);
        assert!(p.settings.position_lock);
        assert_eq!(p.settings.scaling, Scaling::Fill);
        assert_eq!(p.settings.loudness_scale, LoudnessScale::Ebu18);
    }

    #[test]
    fn grade_link_made_only_edit_produces_change_and_round_trips() {
        use super::{changed, to_json, undo_step};
        use crate::model::{Grade, GradeLink, Project, Settings};

        let mut before = Project::new(Settings::default());
        let mut tl = before.new_timeline("T1".into(), String::new());
        let mut g = Grade::usual([1920.0, 1080.0]);
        g.output = Some(GradeLink {
            made: 1,
            ..GradeLink::picture(1)
        });
        tl.grade = Some(g);
        before.add_timeline(tl);

        let mut after = before.clone();
        after.timeline_mut().unwrap().grade.as_mut().unwrap().output = Some(GradeLink {
            made: 2,
            ..GradeLink::picture(1)
        });

        let diff = changed(&mut before, &mut after).unwrap();
        let val = serde_json::to_value(&diff).unwrap();
        assert_eq!(
            val["fields"]["timelines"]["items"]["changed"]["t1"]["fields"]["grade"]["fields"]["output"]
                ["fields"]["made"],
            serde_json::json!({"set": {"was": 1, "is": 2}})
        );

        let mut round_trip = after.clone();
        undo_step(&mut round_trip, &diff, false).unwrap();
        assert_eq!(to_json(&round_trip), to_json(&before));
        undo_step(&mut round_trip, &diff, true).unwrap();
        assert_eq!(to_json(&round_trip), to_json(&after));
    }

    #[test]
    fn project_set_rejects_fps_change_when_timelines_exist() {
        use super::project_set;
        use crate::model::{Project, Settings};
        use crate::request::ProjectSet;
        use crate::test_support::FakeEnv;
        use crate::time::Rational;

        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("T1".into(), String::new());
        p.add_timeline(tl);
        let err = project_set(
            &mut p,
            &ProjectSet {
                fps: Some(Rational::new(24, 1).unwrap()),
                ..Default::default()
            },
            &FakeEnv::default(),
        )
        .unwrap_err();
        assert_eq!(
            err.message,
            "the project frame rate can only change while the project has no timelines"
        );
    }

    #[test]
    fn edit_copy_with_timeline_reads_inactive_timeline_without_switching() {
        use crate::request::Envelope;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, true)]);
        let t1 = f.editor.project().open_id().unwrap().to_string();
        let make = Envelope::from_json(json!({
            "method": "timeline.new",
            "params": { "name": "Source" }
        }))
        .unwrap();
        let _ = f.editor.apply(make, &f.env, None).unwrap();
        let t2 = f.editor.project().open_id().unwrap().to_string();
        let c = f.append("m1", 0, 30);
        let back = Envelope::from_json(json!({
            "method": "timeline.open",
            "params": { "timeline": t1 }
        }))
        .unwrap();
        let _ = f.editor.apply(back, &f.env, None).unwrap();

        let copy = Envelope::from_json(json!({
            "method": "edit.copy",
            "params": { "clips": [c], "timeline": t2 }
        }))
        .unwrap();
        let copied = f.editor.apply(copy, &f.env, None).unwrap();
        assert_eq!(copied.result["clips"].as_array().unwrap().len(), 2);
        assert_eq!(f.editor.project().open_id(), Some(t1.as_str()));
    }

    #[test]
    fn media_marks_on_timeline_undo_and_sync_nested() {
        use crate::request::Envelope;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, true)]);
        let t1 = f.editor.project().open_id().unwrap().to_string();
        let make = Envelope::from_json(json!({
            "method": "timeline.new",
            "params": { "name": "Source" }
        }))
        .unwrap();
        let _ = f.editor.apply(make, &f.env, None).unwrap();
        let t2 = f.editor.project().open_id().unwrap().to_string();
        let _ = f.append("m1", 0, 60);
        let back = Envelope::from_json(json!({
            "method": "timeline.open",
            "params": { "timeline": t1 }
        }))
        .unwrap();
        let _ = f.editor.apply(back, &f.env, None).unwrap();

        let set = Envelope::from_json(json!({
            "method": "media.marks.set",
            "params": { "timeline": t2, "in": "10f", "out": "40f" }
        }))
        .unwrap();
        let _ = f.editor.apply(set, &f.env, None).unwrap();
        let p = f.editor.project();
        let k = p.compound(&t2).unwrap();
        assert_eq!(crate::ops::nested::span(p, k), (10, 40));

        let undo = Envelope::from_json(json!({ "method": "history.undo", "params": {} })).unwrap();
        let _ = f.editor.apply(undo, &f.env, None).unwrap();
        let p = f.editor.project();
        let k = p.compound(&t2).unwrap();
        assert_eq!(crate::ops::nested::span(p, k), (0, 60));

        let redo = Envelope::from_json(json!({ "method": "history.redo", "params": {} })).unwrap();
        let _ = f.editor.apply(redo, &f.env, None).unwrap();
        let p = f.editor.project();
        let k = p.compound(&t2).unwrap();
        assert_eq!(crate::ops::nested::span(p, k), (10, 40));

        let clear = Envelope::from_json(json!({
            "method": "media.marks.clear",
            "params": { "timeline": t2 }
        }))
        .unwrap();
        let _ = f.editor.apply(clear, &f.env, None).unwrap();
        let p = f.editor.project();
        let k = p.compound(&t2).unwrap();
        assert_eq!(crate::ops::nested::span(p, k), (0, 60));
    }

    #[test]
    fn edit_paste_exact_tracks_ignores_auto_select_off() {
        use crate::request::Envelope;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, true)]);
        let c = f.append("m1", 0, 30);
        let add = Envelope::from_json(json!({
            "method": "track.add",
            "params": { "kind": "video" }
        }))
        .unwrap();
        let _ = f.editor.apply(add, &f.env, None).unwrap();
        let off = Envelope::from_json(json!({
            "method": "track.set",
            "params": { "track": "V2", "auto_select": false }
        }))
        .unwrap();
        let _ = f.editor.apply(off, &f.env, None).unwrap();

        let copy = Envelope::from_json(json!({
            "method": "edit.copy",
            "params": { "clips": [c] }
        }))
        .unwrap();
        let mut clips = f.editor.apply(copy, &f.env, None).unwrap().result["clips"].clone();
        clips[0]["track"] = json!("V2");
        let paste = Envelope::from_json(json!({
            "method": "edit.paste",
            "params": {
                "clips": [clips[0].clone()],
                "at": "40f",
                "insert": false,
                "exact_tracks": true
            }
        }))
        .unwrap();
        let pasted = f.editor.apply(paste, &f.env, None).unwrap();
        let id = pasted.result["clips"][0].as_str().unwrap();
        let (ti, _) = f.editor.project().find_clip(id).unwrap();
        assert_eq!(f.editor.project().tracks[ti].id, "V2");
    }

    #[test]
    fn edit_copy_and_cut_range_respect_auto_select_and_across() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 60);
        f.ok(json!({ "method": "track.add", "params": { "kind": "video" } }));
        f.ok(json!({
            "method": "edit.overwrite",
            "params": { "media": "m1", "range": "0f..60f", "at": "0f", "track": "V2" }
        }));
        f.ok(json!({
            "method": "track.set",
            "params": { "track": "V2", "auto_select": false, "sync_lock": false }
        }));
        let copied = f.ok(json!({
            "method": "edit.copy",
            "params": { "range": "10f..30f", "auto_select": true }
        }));
        let clips = copied.result["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0]["track"], "V1");
        assert_eq!(clips[0]["duration"], 20);
        let cut = f.ok(json!({
            "method": "edit.cut",
            "params": { "range": "10f..30f", "auto_select": true, "across": true }
        }));
        assert_eq!(cut.result["clips"].as_array().unwrap().len(), 1);
        let p = f.editor.project();
        let v1_end = p.track("V1").unwrap().clips.iter().map(|c| c.end()).max();
        let v2_end = p.track("V2").unwrap().clips.iter().map(|c| c.end()).max();
        assert_eq!((v1_end, v2_end), (Some(40), Some(60)));
    }

    #[test]
    fn edit_cut_range_lifts_only_auto_select_tracks() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 60);
        f.ok(json!({ "method": "track.add", "params": { "kind": "video" } }));
        f.ok(json!({
            "method": "edit.overwrite",
            "params": { "media": "m1", "range": "0f..60f", "at": "0f", "track": "V2" }
        }));
        f.ok(json!({
            "method": "track.set",
            "params": { "track": "V2", "auto_select": false }
        }));
        f.ok(json!({
            "method": "edit.cut",
            "params": { "range": "10f..30f", "auto_select": true }
        }));
        let p = f.editor.project();
        let v1: Vec<(i64, i64)> = p
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.end()))
            .collect();
        let v2: Vec<(i64, i64)> = p
            .track("V2")
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.end()))
            .collect();
        assert_eq!(v1, vec![(0, 10), (30, 60)]);
        assert_eq!(v2, vec![(0, 60)]);
    }

    #[test]
    fn edit_paste_with_at_and_duration_trims_to_range() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, false)]);
        let c1 = f.append("m1", 0, 60);
        let copied = f.ok(json!({ "method": "edit.copy", "params": { "clips": c1 } }));
        let pasted = f.ok(json!({
            "method": "edit.paste",
            "params": {
                "clips": copied.result["clips"],
                "at": "10f",
                "duration": "25f",
                "insert": false
            }
        }));
        let id = pasted.result["clips"][0].as_str().unwrap();
        let clip = f.editor.project().clip(id).unwrap();
        assert_eq!((clip.start, clip.duration), (10, 25));
    }

    #[test]
    fn edit_cut_range_across_respects_position_lock_and_lift() {
        use crate::Envelope;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 60);
        f.ok(json!({ "method": "project.set", "params": { "position_lock": true } }));
        let req = Envelope::from_json(json!({
            "method": "edit.cut",
            "params": { "range": "10f..30f", "auto_select": true, "across": true }
        }))
        .unwrap();
        let cut = f.editor.apply(req, &f.env, Some(50)).unwrap();
        assert!(cut.result.get("playhead").is_none());
        let v1: Vec<(i64, i64)> = f
            .editor
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.end()))
            .collect();
        assert_eq!(v1, vec![(0, 10), (30, 60)]);

        let mut f2 = Fixture::new(&[(10.0, false)]);
        f2.append("m1", 0, 60);
        let req = Envelope::from_json(json!({
            "method": "edit.cut",
            "params": {
                "range": "10f..30f",
                "auto_select": true,
                "across": true,
                "lift": true
            }
        }))
        .unwrap();
        let cut = f2.editor.apply(req, &f2.env, Some(50)).unwrap();
        assert!(cut.result.get("playhead").is_none());
        let v1: Vec<(i64, i64)> = f2
            .editor
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.end()))
            .collect();
        assert_eq!(v1, vec![(0, 10), (30, 60)]);
    }

    #[test]
    fn project_and_timeline_resize_filter_round_trip() {
        use crate::model::ResizeFilter;
        use crate::request::Envelope;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let _ = f.append("m1", 0, 30);
        assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Sharper);
        let set_proj = Envelope::from_json(json!({
            "method": "project.set",
            "params": { "resize_filter": "lanczos" }
        }))
        .unwrap();
        let _ = f.editor.apply(set_proj, &f.env, None).unwrap();
        assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Lanczos);
        let plan = crate::render::flatten_video(f.editor.project(), 0, 1).unwrap();
        assert_eq!(plan.resize_filter, ResizeFilter::Lanczos);
        let new_tl = Envelope::from_json(json!({
            "method": "timeline.new",
            "params": { "name": "BoxTL", "own": { "resize_filter": "box" } }
        }))
        .unwrap();
        let _ = f.editor.apply(new_tl, &f.env, None).unwrap();
        assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Box);
        let own_plan = crate::render::flatten_video(f.editor.project(), 0, 1).unwrap();
        assert_eq!(own_plan.resize_filter, ResizeFilter::Box);
    }
}
