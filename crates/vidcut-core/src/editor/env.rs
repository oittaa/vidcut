use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_edit::ops::{self};
use vidcut_plan::render::RenderPlan;
use vidcut_project::analysis::{Detections, Look, Loudness, PictureStats};
use vidcut_project::folder::Folder;
use vidcut_project::model::{
    ImageSequence, Media, MediaInfo, PowerGrades, PowerGradesDelta, Project,
};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{self, Speech};

use vidcut_project::sources::Sources;

use super::*;
use vidcut_project::lookup;

pub(super) struct HeldPowerGrades<'a> {
    env: &'a dyn Env,
    pub now: PowerGrades,
    _lock: Option<std::fs::File>,
}

impl<'a> HeldPowerGrades<'a> {
    pub(crate) fn take(env: &'a dyn Env) -> Result<Self> {
        let lock = env.lock_powergrades()?;
        Ok(Self {
            env,
            now: env.load_powergrades()?,
            _lock: lock,
        })
    }

    pub(crate) fn save(mut self, deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
        for (delta, forward) in deltas {
            delta.apply(&mut self.now, *forward);
        }
        self.env.save_powergrades(&self.now)
    }
}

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

pub trait Env: Sources {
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
        vidcut_project::folder::read(dir)
    }

    fn proxy_present(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn picture_stats(&self, media: &Media) -> Result<Arc<PictureStats>>;

    fn auto_balance(
        &self,
        plan: &RenderPlan,
        legacy: bool,
    ) -> Result<vidcut_project::auto_color::AutoResult> {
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

    fn load_powergrades(&self) -> Result<PowerGrades> {
        let path = self.powergrades_dir().join("library.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Error::invalid(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PowerGrades::default()),
            Err(e) => Err(Error::usage(format!("{}: {e}", path.display()))),
        }
    }

    fn save_powergrades(&self, pg: &PowerGrades) -> Result<()> {
        let dir = self.powergrades_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        let path = dir.join("library.json");
        let bytes = serde_json::to_vec_pretty(pg)
            .map_err(|e| Error::internal(format!("saving PowerGrades: {e}")))?;
        vidcut_system::temp::write(&path, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))
    }

    fn lock_powergrades(&self) -> Result<Option<std::fs::File>> {
        let path = self.powergrades_dir().join("library.json");
        vidcut_system::temp::lock(&path)
            .map(Some)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))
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
        vidcut_system::temp::write(&dst, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", dst.display())))
    }

    fn subject_masks(
        &self,
        plan: &RenderPlan,
        size: vidcut_project::masks::Size,
        subjects: &[Vec<vidcut_project::masks::Point>],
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

    fn voice_isolation(&self, download: bool) -> Result<()> {
        let _ = download;
        Err(Error::usage("voice isolation runs in the vidcut program"))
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
        follow: vidcut_project::analysis::Follow,
        download: bool,
    ) -> Result<Arc<vidcut_project::analysis::Tracked>> {
        let _ = (media, plan, follow, download);
        Err(Error::usage(
            "a thing in a picture is followed by the vidcut program",
        ))
    }

    fn shake(
        &self,
        media: &[Media],
        plan: &RenderPlan,
        look: vidcut_project::analysis::Shaky,
    ) -> Result<Arc<vidcut_project::analysis::Shake>> {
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
        look: vidcut_project::analysis::WindowLook,
    ) -> Result<Arc<vidcut_project::analysis::WindowFlow>> {
        let _ = (media, plan, look);
        Err(Error::usage("a window is tracked by the vidcut program"))
    }

    fn ai_upscaler(&self, upscaler: vidcut_project::model::Upscaler, download: bool) -> Result<()> {
        let _ = (upscaler, download);
        Err(Error::usage("the AI upscalers run in the vidcut program"))
    }

    fn interpolator(&self, retime: vidcut_project::model::Retime, download: bool) -> Result<()> {
        let _ = (retime, download);
        Err(Error::usage(
            "the frame interpolation models run in the vidcut program",
        ))
    }

    fn media_details(&self, media: &Media) -> Result<vidcut_project::model::MediaDetails> {
        let _ = media;
        Err(Error::usage("files are read by the vidcut program"))
    }

    fn transcripts(&self, media: &Media, stream: u32) -> Result<Vec<crate::transcripts::Kept>> {
        let _ = (media, stream);
        Ok(Vec::new())
    }

    fn audio_plugins(&self) -> vidcut_project::plugins::PluginCatalog {
        vidcut_project::plugins::PluginCatalog::default()
    }

    fn index_layout(&self, name: &str) -> Option<vidcut_settings::preferences::IndexColumnLayout> {
        let _ = name;
        None
    }

    fn marker_thumbs(
        &self,
        project: &Project,
        sheet_id: &SheetId,
        rows: &[lookup::index::MarkerRow],
    ) -> Vec<Option<ops::markers_pdf::ThumbRgb>> {
        let _ = (project, sheet_id, rows);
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

    fn known_voices(&self) -> Result<vidcut_project::voices::Library> {
        Ok(vidcut_project::voices::Library::default())
    }

    fn save_known_voice(
        &self,
        voice: Option<&str>,
        name: Option<&str>,
        color: Option<String>,
        sample: vidcut_project::voices::VoiceSample,
        model: &str,
        dry_run: bool,
    ) -> Result<(vidcut_project::voices::KnownVoice, bool, PathBuf)> {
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
    ) -> Result<std::collections::BTreeMap<u32, vidcut_project::voices::Signature>> {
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
    ) -> Result<vidcut_project::voices::Signature> {
        let _ = (media, stream, plan, start, end, download);
        Err(Error::usage(
            "voice signatures are measured by the vidcut program",
        ))
    }

    fn local_stamp(&self) -> String;

    fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        dry_run: bool,
    ) -> Result<GeneratedProxy>;

    fn proxy_rules(&self) -> vidcut_settings::preferences::Proxies {
        vidcut_settings::preferences::Proxies::default()
    }

    fn still_duration(&self) -> vidcut_project::time::TimeSpec {
        vidcut_settings::preferences::Editing::default().still_duration
    }

    fn decompose_on_edit(&self) -> bool {
        vidcut_settings::preferences::Editing::default().decompose_on_edit
    }

    fn create_tracks_on_edit(&self) -> bool {
        vidcut_settings::preferences::Editing::default().create_tracks_on_edit
    }

    fn automation_glide_ms(&self) -> u32 {
        vidcut_settings::preferences::Editing::default().automation_glide_ms
    }

    fn follows_edits(&self) -> bool {
        false
    }

    fn printer_lights(&self) -> vidcut_settings::preferences::ColorPrefs {
        vidcut_settings::preferences::ColorPrefs::default()
    }

    fn looks(&self, kind: vidcut_settings::looks::LookKind) -> vidcut_settings::looks::Listing {
        let _ = kind;
        vidcut_settings::looks::Listing::default()
    }

    fn fillers(&self, language: &str) -> Option<Vec<String>> {
        let _ = language;
        None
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
        if lookup::timelines::is_otioz(path) {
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
