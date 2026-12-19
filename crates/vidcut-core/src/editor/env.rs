use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_edit::ops::{self};
use vidcut_project::analysis::{
    Detections, Look, Loudness, PictureStats, SilenceSettings, SpeechSettings,
};
use vidcut_project::duck::Graph;
use vidcut_project::folder::Folder;
use vidcut_project::measure::{PlanSpec, SilentTarget};
use vidcut_project::model::{
    Duck, ImageSequence, Media, MediaInfo, PowerGrades, PowerGradesDelta, Project, TimelineSpace,
    TrackId,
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

    fn read_folder(&self, dir: &Path) -> Result<Folder>;

    fn proxy_present(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn picture_stats(&self, media: &Media) -> Result<Arc<PictureStats>>;

    fn timeline_colors(&self, p: &Project, sheet_id: &SheetId) -> TimelineSpace {
        let _ = (p, sheet_id);
        TimelineSpace::Sdr
    }

    fn auto_balance(
        &self,
        p: &Project,
        spec: &PlanSpec,
        legacy: bool,
    ) -> Result<vidcut_project::auto_color::AutoResult> {
        let _ = (p, spec, legacy);
        Err(Error::usage(
            "Auto Color reads the picture in the vidcut program",
        ))
    }

    fn picked_color(&self, p: &Project, spec: &PlanSpec, place: [f64; 2]) -> Result<[f64; 3]> {
        let _ = (p, spec, place);
        Err(Error::usage(
            "the picker reads the picture in the vidcut program",
        ))
    }

    fn picked_colors(
        &self,
        p: &Project,
        spec: &PlanSpec,
        places: &[[f64; 2]],
    ) -> Result<Vec<[f64; 3]>> {
        places
            .iter()
            .map(|&place| self.picked_color(p, spec, place))
            .collect()
    }

    fn still(&self, p: &Project, spec: &PlanSpec, dry_run: bool) -> Result<String> {
        let _ = (p, spec, dry_run);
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
        p: &Project,
        spec: &PlanSpec,
        size: vidcut_project::masks::Size,
        subjects: &[Vec<vidcut_project::masks::Point>],
        download: bool,
    ) -> Result<Vec<Arc<[f32]>>> {
        let _ = (p, spec, size, subjects, download);
        Err(Error::usage(
            "the Magic Mask reads the picture in the vidcut program",
        ))
    }

    fn subject_tracks(
        &self,
        p: &Project,
        need: &TrackNeed,
        each: &mut dyn FnMut(i64, Vec<Arc<[f32]>>) -> Result<()>,
    ) -> Result<()> {
        let _ = (p, need, each);
        Err(Error::usage(
            "the Magic Mask reads the picture in the vidcut program",
        ))
    }

    fn loudness(&self, p: &Project, spec: &PlanSpec) -> Result<Loudness>;

    fn transcribe(
        &self,
        p: &Project,
        spec: &PlanSpec,
        asked: &transcript::Asked,
    ) -> Result<Arc<Speech>> {
        let _ = (p, spec, asked);
        Err(Error::usage("speech is transcribed by the vidcut program"))
    }

    fn ducking_graph(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
        d: &Duck,
        range: (i64, i64),
    ) -> Result<Graph> {
        let _ = (p, sheet_id, target, d, range);
        Err(Error::usage("ducking is measured by the vidcut program"))
    }

    fn measure_ducking(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
        d: &Duck,
        download: bool,
    ) -> Result<()> {
        let _ = (p, sheet_id, target, d, download);
        Err(Error::usage("ducking is measured by the vidcut program"))
    }

    fn heard_speech(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        heard: &[TrackId],
        download: bool,
    ) -> Result<Vec<(f64, f64)>> {
        let _ = (p, sheet_id, heard, download);
        Err(Error::usage("speech is detected by the vidcut program"))
    }

    fn silent_parts(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: SilentTarget,
        settings: &SilenceSettings,
        speech: Option<&SpeechSettings>,
        download: bool,
    ) -> Result<Vec<(i64, i64)>> {
        let _ = (p, sheet_id, target, settings, speech, download);
        Err(Error::usage("silence is measured by the vidcut program"))
    }

    fn quiet_edges(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        spans: &[(i64, i64)],
        reach_secs: f64,
    ) -> Result<Vec<(i64, i64)>> {
        let _ = (p, sheet_id, spans, reach_secs);
        Err(Error::usage("silence is measured by the vidcut program"))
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
        p: &Project,
        media: &Media,
        spec: &PlanSpec,
        follow: vidcut_project::analysis::Follow,
        download: bool,
    ) -> Result<Arc<vidcut_project::analysis::Tracked>> {
        let _ = (p, media, spec, follow, download);
        Err(Error::usage(
            "a thing in a picture is followed by the vidcut program",
        ))
    }

    fn shake(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        look: vidcut_project::analysis::Shaky,
    ) -> Result<Arc<vidcut_project::analysis::Shake>> {
        let _ = (p, media, spec, look);
        Err(Error::usage(
            "the motion of the camera is measured by the vidcut program",
        ))
    }

    fn lens_distortion(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        frame: i64,
    ) -> Result<f64> {
        let _ = (p, media, spec, frame);
        Err(Error::usage(
            "lens distortion is measured by the vidcut program",
        ))
    }

    fn window_flow(
        &self,
        p: &Project,
        media: &[Media],
        spec: &PlanSpec,
        look: vidcut_project::analysis::WindowLook,
    ) -> Result<Arc<vidcut_project::analysis::WindowFlow>> {
        let _ = (p, media, spec, look);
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
        p: &Project,
        media: &Media,
        stream: u32,
        spec: &PlanSpec,
        asked: &transcript::Asked,
    ) -> Result<Arc<Speech>> {
        let _ = (p, media, stream, spec, asked);
        Err(Error::usage("speech is transcribed by the vidcut program"))
    }

    fn transcribe_files(
        &self,
        p: &Project,
        files: &[(&Media, u32, PlanSpec)],
        asked: &transcript::Asked,
    ) -> Result<Vec<Arc<Speech>>> {
        files
            .iter()
            .map(|(m, s, spec)| self.transcribe_media(p, m, *s, spec, asked))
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
        p: &Project,
        media: &Media,
        stream: u32,
        spec: &PlanSpec,
        speech: &Speech,
        download: bool,
    ) -> Result<std::collections::BTreeMap<u32, vidcut_project::voices::Signature>> {
        let _ = (p, media, stream, spec, download);
        Ok(speech.signatures.clone())
    }

    fn voice_span_signature(
        &self,
        p: &Project,
        (media, stream): (&Media, u32),
        spec: &PlanSpec,
        (start, end): (f64, f64),
        download: bool,
    ) -> Result<vidcut_project::voices::Signature> {
        let _ = (p, media, stream, spec, start, end, download);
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
    ) -> Result<vidcut_interop::TimelineFile> {
        let _ = (unpack, write);
        if lookup::timelines::is_otioz(path) {
            return Err(Error::usage(format!(
                "{}: .otioz bundles are read by the vidcut program",
                path.display()
            )));
        }
        vidcut_interop::read_timeline_file(path)
    }
}
