use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::analysis::{AudioLevels, Detections, Look, Loudness, PictureStats, VoiceActivity};
use crate::error::{Error, ErrorCode, Result};
use crate::folder::Folder;
use crate::model::{
    ImageSequence, Media, MediaInfo, PowerGrades, PowerGradesDelta, Project, Subject,
};
use crate::ops::{self};
use crate::render::RenderPlan;
use crate::time::Rational;
use crate::transcript::{self, Speech};

use super::*;

pub(super) struct HeldPowerGrades<'a> {
    env: &'a dyn Env,
    pub now: PowerGrades,
    _lock: Option<std::fs::File>,
}

impl<'a> HeldPowerGrades<'a> {
    pub fn take(env: &'a dyn Env) -> Result<Self> {
        let lock = env.lock_powergrades()?;
        Ok(Self {
            env,
            now: env.load_powergrades()?,
            _lock: lock,
        })
    }

    pub fn save(mut self, deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
        for (delta, forward) in deltas {
            delta.apply(&mut self.now, *forward);
        }
        self.env.save_powergrades(&self.now)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProbedMedia {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
    pub info: MediaInfo,
    pub sequence: Option<ImageSequence>,
    pub fingerprint: Option<String>,
    pub subtitles: Option<crate::model::SubtitleFile>,
    pub font: Option<crate::model::FontFile>,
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
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", parent.display())))?;
        }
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
        crate::temp::write(&path, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))
    }

    fn lock_powergrades(&self) -> Result<Option<std::fs::File>> {
        let path = self.powergrades_dir().join("library.json");
        crate::temp::lock(&path)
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
        crate::temp::write(&dst, &bytes)
            .map_err(|e| Error::usage(format!("{}: {e}", dst.display())))
    }

    fn export_still_image(
        &self,
        src_exr: &Path,
        format: crate::model::StillFormat,
        display_lut: Option<&Path>,
        out: &Path,
    ) -> Result<()> {
        let _ = (src_exr, format, display_lut, out);
        Err(Error::usage(
            "exporting still images runs in the vidcut program",
        ))
    }

    fn import_still_image(
        &self,
        src_image: Option<&Path>,
        output_lut: Option<&Path>,
        dest_dir: &Path,
    ) -> Result<String> {
        let _ = (src_image, output_lut, dest_dir);
        Err(Error::usage(
            "importing still images runs in the vidcut program",
        ))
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
