use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use vidcut_project::model::{MediaId, Project, SheetId};

use vidcut_base::lru::Lru;
use vidcut_base::{Error, Result};
use vidcut_edit::ProbedMedia;
use vidcut_edit::editor::GeneratedProxy;
use vidcut_edit::transcripts::Kept;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Measured;
use vidcut_project::analysis::{
    AudioLevels, BusLoudness, Detections, Listen, Look, PictureStats, Shake, Shaky, SoundEnvelope,
    SoundMatch, Tracked, VoiceActivity, WindowFlow, WindowLook,
};
use vidcut_project::auto_color::AutoResult;
use vidcut_project::fingerprint;
use vidcut_project::fingerprint::Origin;
use vidcut_project::model::{
    AudioInfo, DuckDetect, FieldOrder, Hdr, Media, MediaInfo, StartTimecode, StillSidecar, Subject,
    VideoInfo, proxy_size,
};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Asked, Speech};
use vidcut_render::audio::mixed_cached;
use vidcut_render::renderer::Finish;
use vidcut_render::video::Sizes;
use vidcut_storage::cache;

use vidcut_project::lookup;

const MEMOS_KEPT: usize = 16;
type Memo<T> = Mutex<Lru<MeasureKey, Arc<T>, MEMOS_KEPT>>;

#[derive(Debug, Default)]
struct Memos {
    levels: Memo<AudioLevels>,
    smart_switch: Memo<SoundEnvelope>,
    pictures: Memo<PictureStats>,
    voices: Memo<VoiceActivity>,
    subjects: Memo<Detections>,
    tracks: Memo<Tracked>,
    shakes: Memo<Shake>,
    lens: Memo<f64>,
    flows: Memo<WindowFlow>,
    transcripts: Mutex<Lru<(Origin, u32), Vec<Kept>, MEMOS_KEPT>>,
}

#[derive(Clone, Debug, Default)]
pub struct AvEnv {
    project_dir: Option<PathBuf>,
    project_name: Option<String>,
    heard_only: bool,
    memos: Arc<Memos>,
    handed: Handed,
    follows: bool,
    prefs: Arc<vidcut_settings::preferences::Preferences>,
    caches: Arc<crate::caches::EngineCaches>,
}

#[derive(Debug, Default)]
struct UnpackedInner {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    committed: bool,
}

impl Drop for UnpackedInner {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        vidcut_interop::bundle::remove_unpacked(&self.files, &self.dirs);
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Unpacked(Arc<Mutex<UnpackedInner>>);

impl Unpacked {
    pub(crate) fn commit(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .committed = true;
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Hand {
    Unpacked(Unpacked),
}

pub(crate) type Handed = Vec<(MeasureKey, Hand)>;

impl AvEnv {
    pub(crate) fn for_project(
        project_file: &Path,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    ) -> Self {
        Self {
            project_dir: project_file.parent().map(Path::to_path_buf),
            project_name: project_file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned()),
            prefs,
            caches,
            ..Self::default()
        }
    }

    pub(crate) fn with_prefs(
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    ) -> Self {
        Self {
            prefs,
            caches,
            ..Self::default()
        }
    }

    fn gpu_decoding(&self) -> crate::system::GpuDecoding {
        crate::system::GpuDecoding::of(&self.prefs.gpu)
    }

    fn gpu_acceleration(&self) -> bool {
        self.prefs.gpu.acceleration
    }

    pub(crate) fn heard_only(self) -> Self {
        Self {
            heard_only: true,
            ..self
        }
    }

    pub(crate) fn with_tracks(self, handed: Handed) -> Self {
        Self { handed, ..self }
    }

    pub(crate) fn commit_unpacked(&self) {
        for (_, h) in &self.handed {
            let Hand::Unpacked(u) = h;
            u.commit();
        }
    }

    pub(crate) fn proxy_dir(&self) -> PathBuf {
        cache::proxies_dir(&self.prefs.playback_files, self.project_dir.as_deref())
    }

    pub(crate) fn stills_dir(&self) -> PathBuf {
        cache::stills_dir(&self.prefs.playback_files, self.project_dir.as_deref())
    }

    pub(crate) fn powergrades_dir(&self) -> PathBuf {
        vidcut_storage::app_db::powergrades_dir()
    }

    pub(crate) fn looks_listing(
        &self,
        kind: vidcut_settings::looks::LookKind,
    ) -> vidcut_settings::looks::Listing {
        crate::looks::read(&vidcut_storage::settings::looks::dir(), kind)
    }

    pub(crate) fn settings_for(
        &self,
        request: &vidcut_commands::Request,
    ) -> vidcut_edit::EditSettings {
        self.settings_with(
            request.uses_audio_plugins(),
            request.uses_dynamics_presets(),
        )
    }

    pub(crate) fn default_settings(&self) -> vidcut_edit::EditSettings {
        self.settings_with(false, false)
    }

    pub(crate) fn settings_for_all(
        &self,
        requests: &[vidcut_commands::Request],
    ) -> vidcut_edit::EditSettings {
        self.settings_with(
            requests
                .iter()
                .any(vidcut_commands::Request::uses_audio_plugins),
            requests
                .iter()
                .any(vidcut_commands::Request::uses_dynamics_presets),
        )
    }

    fn settings_with(
        &self,
        load_plugins: bool,
        load_dynamics_presets: bool,
    ) -> vidcut_edit::EditSettings {
        let prefs = &*self.prefs;
        let looks_dir = vidcut_storage::settings::looks::dir();
        let dynamics_presets = if load_dynamics_presets {
            vidcut_storage::settings::dynamics::list_user_presets(
                &vidcut_storage::settings::dynamics::presets_dir(),
            )
        } else {
            Vec::new()
        };
        let local_stamp = vidcut_project::when::local_time(vidcut_system::time::now_ms())
            .map_or_else(String::new, |t| t.full().replacen(' ', "-", 1));
        let audio_plugins = if load_plugins {
            crate::cache_store::ready();
            let cfg = crate::system::audio_plugin_scan_config(prefs);
            self.caches.render.plugin_catalog(&cfg)
        } else {
            vidcut_project::plugins::PluginCatalog::default()
        };
        vidcut_edit::EditSettings {
            proxy_rules: prefs.proxies.clone(),
            still_duration: prefs.editing.still_duration.clone(),
            decompose_on_edit: prefs.editing.decompose_on_edit,
            create_tracks_on_edit: prefs.editing.create_tracks_on_edit,
            automation_glide_ms: prefs.editing.automation_glide_ms,
            follows_edits: self.follows,
            printer_lights: prefs.color,
            subtitle_looks: crate::looks::read(
                &looks_dir,
                vidcut_settings::looks::LookKind::Subtitles,
            ),
            title_looks: crate::looks::read(&looks_dir, vidcut_settings::looks::LookKind::Titles),
            fillers: prefs.transcripts.fillers.clone(),
            index_layouts: prefs.index_layouts.clone(),
            project_title: self.project_name.clone(),
            local_stamp,
            audio_plugins,
            proxy_dir: cache::proxies_dir(&prefs.playback_files, self.project_dir.as_deref()),
            stills_dir: cache::stills_dir(&prefs.playback_files, self.project_dir.as_deref()),
            voiceovers_dir: (self.project_dir.as_deref()).map(|dir| dir.join("voiceovers")),
            powergrades_dir: vidcut_storage::app_db::powergrades_dir(),
            dynamics_presets,
        }
    }

    fn plan_digest(plan: &RenderPlan) -> Result<String> {
        let luts = vidcut_media::files::lut_stamps(plan.lut_files());
        plan.digest(&luts)
    }

    pub(crate) fn window_flow(
        &self,
        media: &[Media],
        plan: &RenderPlan,
        look: WindowLook,
    ) -> Result<(MeasureKey, Arc<WindowFlow>)> {
        let finds: String = (look.finds.iter())
            .map(|f| format!("{f:?}"))
            .collect::<Vec<_>>()
            .join("+");
        let region: Vec<i64> = (look.region.iter().chain([&look.middle]).flatten())
            .map(|v| (v * 1e3).round() as i64)
            .collect();
        let region = format!("{region:?}");
        let key = format!(
            "{}-{}-{}-{}-{}-{:?}-{finds}-{}",
            vidcut_analysis::stabilize::window::name(),
            Self::plan_digest(plan)?,
            look.at,
            look.frames.0,
            look.frames.1,
            look.way,
            vidcut_project::fingerprint::digest(region.as_bytes()),
        );
        let key = analysis_of(media, &key);
        let memo = || {
            self.memos
                .flows
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(v) = memo().get(&key).cloned() {
            return Ok((key, v));
        }
        if let Some(v) = on_disk(&key, WindowFlow::from_bytes) {
            let v = Arc::new(v);
            memo().insert(key.clone(), v.clone());
            return Ok((key, v));
        }
        let source = media.first().map(|m| m.path.clone()).unwrap_or_default();
        let decoder = self.gpu_decoding().own_decoder();
        let v = vidcut_analysis::stabilize::window::measure(
            plan,
            &look,
            decoder.as_ref(),
            &source,
            self.gpu_acceleration(),
        )
        .map_err(av_error)?;
        let v = Arc::new(v);
        if v.whole {
            let (ext, origin) = &key;
            let _ = cache::analysis::write(origin, ext, &origin.stamp(&v.to_bytes()));
            memo().insert(key.clone(), v.clone());
        }
        Ok((key, v))
    }

    pub(crate) fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(format!("{}: {e}", path.display())),
            _ => Error::usage(format!("{}: {e}", path.display())),
        })
    }

    pub(crate) fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    pub(crate) fn present(&self, m: &Media) -> bool {
        !vidcut_system::dirs::from_another_system(&m.path) && m.path.is_file()
    }

    pub(crate) fn find_files(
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

    pub(crate) fn copy_still(&self, from_dir: &Path, to_dir: &Path, name: &str) -> Result<()> {
        cache::copy_still(from_dir, to_dir, name).map_err(|e| Error::usage(e.to_string()))
    }

    pub(crate) fn export_still_image(
        &self,
        src_exr: &Path,
        format: vidcut_project::model::StillFormat,
        display_lut: Option<&Path>,
        out: &Path,
    ) -> Result<()> {
        let lut = match display_lut {
            Some(path) => {
                let bytes = std::fs::read(path)
                    .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
                Some(vidcut_project::cube::read(path, &bytes).map_err(Error::invalid)?)
            }
            None => None,
        };
        vidcut_export::export::still::export_still_image(src_exr, format, lut.as_ref(), out)
            .map_err(av_error)
    }

    pub(crate) fn import_still_image(
        &self,
        src_image: Option<&Path>,
        output_lut: Option<&Path>,
        dest_dir: &Path,
        write: bool,
    ) -> Result<String> {
        let lut = match output_lut {
            Some(path) => {
                let bytes = std::fs::read(path)
                    .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
                Some(vidcut_project::cube::read(path, &bytes).map_err(Error::invalid)?)
            }
            None => None,
        };
        vidcut_export::export::still::import_still_image_if(
            src_image,
            lut.as_ref(),
            dest_dir,
            write,
        )
        .map_err(av_error)
    }

    pub(crate) fn write_still_sidecar(&self, path: &Path, sidecar: &StillSidecar) -> Result<()> {
        vidcut_interop::still::write(path, sidecar)
    }

    pub(crate) fn read_still_sidecar(&self, path: &Path, fps: Rational) -> Result<StillSidecar> {
        vidcut_interop::still::read(path, fps)
    }

    pub(crate) fn read_folder(&self, dir: &Path) -> Result<vidcut_project::folder::Folder> {
        vidcut_media::files::read_folder(dir)
    }

    pub(crate) fn probe(&self, path: &Path) -> Result<ProbedMedia> {
        let canonical = vidcut_system::dirs::canonical(path)
            .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
        let meta = std::fs::metadata(&canonical)
            .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
        if !meta.is_file() {
            return Err(Error::media(format!(
                "{}: not a regular file",
                path.display()
            )));
        }
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i64);
        if vidcut_project::folder::is_font(&canonical) {
            let bytes = vidcut_media::files::read_font(&canonical).map_err(Error::media)?;
            let font = vidcut_render::burn::probe_font(&canonical, bytes).map_err(Error::media)?;
            let format = canonical
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| "font".into());
            return Ok(ProbedMedia {
                fingerprint: vidcut_media::files::fingerprint_file(&canonical).ok(),
                path: canonical,
                size: meta.len(),
                mtime_ns,
                info: MediaInfo {
                    format,
                    duration: 0.0,
                    start_time: 0.0,
                    video: None,
                    audio: Vec::new(),
                    timecode: None,
                },
                sequence: None,
                subtitles: None,
                font: Some(font),
                tags: Default::default(),
            });
        }
        if vidcut_interop::subtitles::is_file(&canonical) {
            let bytes = std::fs::read(&canonical)
                .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
            let (info, file) = vidcut_interop::subtitles::pool_item(&bytes, &canonical)?;
            return Ok(ProbedMedia {
                fingerprint: vidcut_media::files::fingerprint_file(&canonical).ok(),
                path: canonical,
                size: meta.len(),
                mtime_ns,
                info,
                subtitles: Some(file),
                ..ProbedMedia::default()
            });
        }
        let decoder = self.gpu_decoding().own_decoder();
        let info = vidcut_media::probe::probe(&canonical, decoder.as_ref())
            .map_err(|e| Error::media(e.to_string()))?;
        Ok(ProbedMedia {
            fingerprint: vidcut_media::files::fingerprint_file(&canonical).ok(),
            path: canonical,
            size: meta.len(),
            mtime_ns,
            info: convert(&info)?,
            tags: info.tags,
            ..ProbedMedia::default()
        })
    }

    pub(crate) fn probe_sequence(&self, path: &Path, rate: Rational) -> Result<ProbedMedia> {
        let canonical = vidcut_system::dirs::canonical(path)
            .map_err(|e| Error::media(format!("{}: {e}", path.display())))?;
        let sequence = vidcut_media::files::find_sequence(&canonical)?;
        let dir = canonical.parent().unwrap_or(Path::new("/"));
        let first = sequence.file(dir, 0);
        let mut probed = self.probe(&first)?;
        let info = vidcut_media::probe::probe_sequence(
            &dir.join(&sequence.pattern),
            sequence.first,
            sequence.count,
            rate,
        )
        .map_err(|e| Error::media(e.to_string()))?;
        probed.info = convert(&info)?;
        if let Some(v) = probed.info.video.as_mut() {
            (v.fps, v.vfr) = (rate, false);
        }
        (probed.size, probed.mtime_ns) = (0..sequence.count)
            .filter_map(|k| std::fs::metadata(sequence.file(dir, k)).ok())
            .fold((0, 0), |(size, newest), meta| {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as i64);
                (size + meta.len(), newest.max(mtime))
            });
        let picture = |k: u64| sequence.file(dir, k);
        probed.fingerprint = vidcut_media::files::fingerprint_pictures(
            &picture(0),
            &picture(sequence.count / 2),
            &picture(sequence.count.saturating_sub(1)),
        )
        .ok();
        probed.sequence = Some(sequence);
        Ok(probed)
    }

    pub(crate) fn still(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
        dry_run: bool,
    ) -> Result<String> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        let name = format!("{}.exr", Self::plan_digest(plan)?);
        let dir = self.stills_dir();
        let path = dir.join(&name);
        if dry_run || path.is_file() {
            return Ok(name);
        }
        if self.heard_only {
            return Err(Error::conflict(
                "the picture changed while the still was drawn; grab it again",
            ));
        }
        crate::export::still(plan, &path, &self.gpu_decoding(), &self.caches.render)?;
        Ok(name)
    }

    pub(crate) fn media_details(
        &self,
        media: &Media,
    ) -> Result<vidcut_project::model::MediaDetails> {
        vidcut_media::probe::details(&media.path)
            .map_err(|e| Error::media(format!("{}: {e}", media.path.display())))
    }

    pub(crate) fn marker_thumbs(
        &self,
        p: &vidcut_project::model::Project,
        sheet_id: &SheetId,
        rows: &[lookup::index::MarkerRow],
    ) -> Vec<Option<vidcut_edit::ops::markers_pdf::ThumbRgb>> {
        let fps = p.fps();
        let decoding = self.gpu_decoding();
        let mut reader = match decoding.own_decoder() {
            Some(gpu) => vidcut_render::renderer::FrameReader::decoding_on(gpu),
            None => vidcut_render::renderer::FrameReader::default(),
        }
        .with_caches(self.caches.render.clone());
        let sizes = Sizes {
            drawn: (160, 90),
            timeline: (p.width(), p.height()),
        };
        let finish = Finish {
            filter: p.resize_filter(),
            fonts: self.caches.render.font_set(&crate::present_fonts(p)),
            ..Default::default()
        };
        rows.iter()
            .map(|r| {
                let pieces = vidcut_plan::render::video_span(p, sheet_id, r.at, r.at + 1).ok()?;
                let img = pieces
                    .iter()
                    .filter(|piece| !matches!(piece, vidcut_plan::render::VideoPiece::Black { .. }))
                    .find_map(|piece| reader.rgba(piece, fps, sizes, finish.clone()).ok())?;
                let mut rgb = Vec::with_capacity((img.width as usize) * (img.height as usize) * 3);
                for px in img.rgba.as_chunks::<4>().0 {
                    rgb.extend_from_slice(&px[..3]);
                }
                Some(vidcut_edit::ops::markers_pdf::ThumbRgb {
                    width: img.width,
                    height: img.height,
                    rgb,
                })
            })
            .collect()
    }

    pub(crate) fn open_timeline(
        &self,
        path: &Path,
        unpack: Option<&Path>,
        write: bool,
    ) -> Result<vidcut_project::imported::TimelineFile> {
        if vidcut_project::lookup::timelines::is_otioz(path) {
            vidcut_interop::bundle::open(path, unpack, write, &self.caches.bundles)
        } else {
            vidcut_interop::read_timeline_file(path)
        }
    }

    pub(crate) fn following(self, follows: bool) -> Self {
        Self { follows, ..self }
    }

    pub(crate) fn track(
        &self,
        media: &Media,
        plan: &RenderPlan,
        follow: vidcut_project::analysis::Follow,
        download: bool,
    ) -> Result<(MeasureKey, Arc<Tracked>)> {
        let dir = vidcut_storage::models::dir();
        if follow.point.is_none() {
            vidcut_ai::vittrack::get_ready(&dir, download).map_err(av_error)?;
        }
        let area = follow.area.map(|v| (v * 1e5).round() as i64);
        let from = follow.from.map(|f| format!("-from{f}")).unwrap_or_default();
        let key = format!(
            "{}-{}-{}-{}-{}-{}-{}-{}-{}-{}{}{from}",
            vidcut_analysis::tracking::name(follow.point.as_ref()),
            Self::plan_digest(plan)?,
            follow.at,
            follow.frames.0,
            follow.frames.1,
            area[0],
            area[1],
            area[2],
            area[3],
            u8::from(follow.backward),
            u8::from(follow.forward),
        );
        let key = analysis_file(media, &key);
        let memo = || {
            self.memos
                .tracks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(v) = memo().get(&key).cloned() {
            return Ok((key, v));
        }
        if let Some(v) = on_disk(&key, Tracked::from_bytes) {
            let v = Arc::new(v);
            memo().insert(key.clone(), v.clone());
            return Ok((key, v));
        }
        let decoder = self.gpu_decoding().own_decoder();
        let ways = (decoder.as_ref(), dir.as_path());
        let v =
            vidcut_analysis::tracking::track(plan, &follow, ways, &media.path).map_err(av_error)?;
        let v = Arc::new(v);
        if v.whole {
            let (ext, origin) = &key;
            let _ = cache::analysis::write(origin, ext, &origin.stamp(&v.to_bytes()));
            memo().insert(key.clone(), v.clone());
        }
        Ok((key, v))
    }
}

fn loud_key(plan: &RenderPlan) -> String {
    #[derive(serde::Serialize)]
    struct Key<'a> {
        audio: &'a [Vec<vidcut_plan::render::AudioPiece>],
        ducking: &'a [vidcut_plan::render::Ducking],
        strips: &'a [vidcut_plan::render::Strip],
        buses: &'a [vidcut_plan::render::BusMix],
        bus: usize,
        frames: i64,
        fps: Rational,
        sample_rate: u32,
        channels: u16,
    }
    let bytes = rmp_serde::to_vec_named(&Key {
        audio: &plan.audio,
        ducking: &plan.ducking,
        strips: &plan.strips,
        buses: &plan.buses,
        bus: plan.bus,
        frames: plan.frames,
        fps: plan.fps,
        sample_rate: plan.sample_rate,
        channels: plan.channels,
    })
    .unwrap_or_default();
    vidcut_project::fingerprint::digest(&bytes)
}

fn heard_key(plan: &RenderPlan, asked: &Asked) -> String {
    #[derive(serde::Serialize)]
    struct Key<'a> {
        audio: &'a [Vec<vidcut_plan::render::AudioPiece>],
        strips: &'a [vidcut_plan::render::Strip],
        frames: i64,
        fps: Rational,
        model: &'a vidcut_project::speech::SpeechModel,
        model_file: &'a Option<std::path::PathBuf>,
        vad_file: &'a Option<std::path::PathBuf>,
        language: &'a Option<String>,
        find: vidcut_project::speech::FindSpeech,
        sound_db: Option<f64>,
        speakers: bool,
        speaker_model: &'a vidcut_project::speech::SpeakerModel,
        xai: &'a Option<vidcut_project::speech::XaiOptions>,
        google: &'a Option<vidcut_project::speech::GoogleOptions>,
    }
    let bytes = rmp_serde::to_vec_named(&Key {
        audio: &plan.audio,
        strips: &plan.strips,
        frames: plan.frames,
        fps: plan.fps,
        model: &asked.model,
        model_file: &asked.model_file,
        vad_file: &asked.vad_file,
        language: &asked.language,
        find: asked.find.unwrap_or_default(),
        sound_db: asked.level(),
        speakers: asked.speakers,
        speaker_model: &asked.speaker_model,
        xai: &asked.xai,
        google: &asked.google,
    })
    .unwrap_or_default();
    vidcut_project::fingerprint::digest(&bytes)
}

const LEVELS_PER_SECOND: u32 = 100;
const FINE_LEVELS_PER_SECOND: u32 = 1000;

pub(crate) type MeasureKey = (String, Origin);

fn on_disk<T>((ext, origin): &MeasureKey, from_bytes: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let read = cache::analysis::read(origin, ext)?;
    from_bytes(origin.check(&read)?)
}

fn sound_envelopes(media: &Media, stream: u32) -> Result<Vec<SoundEnvelope>> {
    let key = analysis_file(media, &format!("envelopes{stream}"));
    if let Some(e) = on_disk(&key, SoundEnvelope::list_from_bytes) {
        return Ok(e);
    }
    let e = vidcut_analysis::analysis::sound_envelopes(&media.path, stream, LEVELS_PER_SECOND)
        .map_err(av_error)?;
    let (ext, origin) = &key;
    let _ = cache::analysis::write(
        origin,
        ext,
        &origin.stamp(&SoundEnvelope::list_to_bytes(&e)),
    );
    Ok(e)
}

fn every_channel(media: &Media) -> Result<Vec<SoundEnvelope>> {
    let mut out = Vec::new();
    for stream in 0..media.info.audio.len() as u32 {
        out.extend(sound_envelopes(media, stream)?);
    }
    Ok(out)
}

fn every_channel_match(a: &Media, b: &Media) -> Result<Option<SoundMatch>> {
    let (ours, theirs) = (every_channel(a)?, every_channel(b)?);
    let found: Vec<SoundMatch> = ours
        .iter()
        .flat_map(|x| {
            theirs
                .iter()
                .filter_map(move |y| vidcut_analysis::analysis::sound_match(x, y))
        })
        .collect();
    Ok(vidcut_edit::multicam::loudest_match(&found))
}

fn measured<T>(
    memo: &Memo<T>,
    key: MeasureKey,
    measure: impl FnOnce() -> vidcut_media::error::Result<T>,
    to_bytes: impl Fn(&T) -> Vec<u8>,
    from_bytes: impl Fn(&[u8]) -> Option<T>,
) -> Result<Arc<T>> {
    let lock = || memo.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(v) = lock().get(&key) {
        return Ok(v.clone());
    }
    let value = match on_disk(&key, from_bytes) {
        Some(v) => v,
        None => {
            let v = measure().map_err(av_error)?;
            let (ext, origin) = &key;
            let _ = cache::analysis::write(origin, ext, &origin.stamp(&to_bytes(&v)));
            v
        }
    };
    let value = Arc::new(value);
    lock().insert(key, value.clone());
    Ok(value)
}

pub(crate) fn measure_key(media: &Media, stream: u32, detect: DuckDetect) -> MeasureKey {
    let what = match detect {
        DuckDetect::Speech => format!("speech{stream}"),
        DuckDetect::Level => format!("peaks{stream}"),
    };
    analysis_file(media, &what)
}

pub(crate) fn measure_duck(
    media: &Media,
    stream: u32,
    detect: DuckDetect,
    download: bool,
    prefs: &Arc<vidcut_settings::preferences::Preferences>,
) -> Result<(MeasureKey, Measured)> {
    let env = AvEnv::with_prefs(prefs.clone(), Arc::default());
    let value = match detect {
        DuckDetect::Speech => Measured::Speech(env.voice_activity(media, stream, download)?),
        DuckDetect::Level => Measured::Levels(env.fine_audio_levels(media, stream)?),
    };
    Ok((measure_key(media, stream, detect), value))
}

fn transcript_ext(stream: u32, key: &str) -> String {
    format!("words{stream}-{key}")
}

fn kept_transcripts(origin: &Origin, stream: u32) -> Vec<Kept> {
    let prefix = format!("{}.words{stream}-", origin.name);
    let mut kept: Vec<(SystemTime, Kept)> = cache::analysis::list_matching(&prefix)
        .into_iter()
        .filter_map(|e| {
            let key = e.name.strip_prefix(&prefix)?.to_string();
            let modified = e.modified?;
            let bytes = cache::analysis::read_named(&e.name)?;
            let speech = rmp_serde::from_slice::<Speech>(origin.check(&bytes)?).ok()?;
            let made = modified.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
            let speech = Arc::new(speech);
            Some((modified, Kept { key, made, speech }))
        })
        .collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
    kept.into_iter().map(|(_, k)| k).collect()
}

pub(crate) fn transcribed<'a>(media: impl Iterator<Item = &'a Media>) -> HashSet<MediaId> {
    let names: HashSet<String> = cache::analysis::list_matching("")
        .into_iter()
        .filter_map(|e| {
            let (origin, ext) = e.name.split_once('.')?;
            ext.strip_prefix("words")?.split_once('-')?;
            Some(origin.to_string())
        })
        .collect();
    media
        .filter(|m| names.contains(&*fingerprint::media_origin(m).name))
        .map(|m| m.id)
        .collect()
}

fn analysis_file(media: &Media, what: &str) -> MeasureKey {
    let origin = fingerprint::media_origin(media);
    (what.to_string(), origin)
}

fn analysis_of(media: &[Media], what: &str) -> MeasureKey {
    if let [one] = media {
        return analysis_file(one, what);
    }
    let texts: Vec<Arc<str>> = media
        .iter()
        .map(|m| fingerprint::media_origin(m).text)
        .collect();
    let text = texts.join(
        "
",
    );
    let origin = Origin {
        name: vidcut_project::fingerprint::short_digest(text.as_bytes()).into(),
        text: text.into(),
    };
    (what.to_string(), origin)
}

fn looked(name: String, look: &Look) -> String {
    let us = |secs: f64| (secs * 1e6).round() as i64;
    format!(
        "{name}-{}-{}-{}",
        us(look.from),
        us(look.to),
        us(look.every)
    )
}

impl AvEnv {
    pub(crate) fn with_audio_sources<T>(
        &self,
        f: impl FnOnce(&vidcut_plan::render::ducking::AudioSources<'_>) -> T,
    ) -> T {
        let audio_levels = |m: &Media, s: u32| self.audio_levels(m, s);
        let fine_audio_levels = |m: &Media, s: u32| self.fine_audio_levels(m, s);
        let voice_activity = |m: &Media, s: u32, dl: bool| self.voice_activity(m, s, dl);
        let sources = vidcut_plan::render::ducking::AudioSources {
            audio_levels: &audio_levels,
            fine_audio_levels: &fine_audio_levels,
            voice_activity: &voice_activity,
        };
        f(&sources)
    }

    pub(crate) fn audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>> {
        measured(
            &self.memos.levels,
            analysis_file(media, &format!("levels{stream}")),
            || vidcut_analysis::analysis::audio_levels(&media.path, stream, LEVELS_PER_SECOND),
            AudioLevels::to_bytes,
            AudioLevels::from_bytes,
        )
    }

    pub(crate) fn fine_audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>> {
        measured(
            &self.memos.levels,
            measure_key(media, stream, DuckDetect::Level),
            || vidcut_analysis::analysis::audio_levels(&media.path, stream, FINE_LEVELS_PER_SECOND),
            AudioLevels::to_bytes,
            AudioLevels::from_bytes,
        )
    }

    pub(crate) fn smart_switch_envelope(
        &self,
        media: &Media,
        stream: u32,
        better: bool,
    ) -> Result<Arc<SoundEnvelope>> {
        let tag = match better {
            true => format!("smartswitch-better-{stream}"),
            false => format!("smartswitch-fast-{stream}"),
        };
        measured(
            &self.memos.smart_switch,
            analysis_file(media, &tag),
            || vidcut_analysis::smart_switch::angle_activity(&media.path, stream, better),
            |e| SoundEnvelope::list_to_bytes(std::slice::from_ref(e)),
            |b| SoundEnvelope::list_from_bytes(b).and_then(|mut v| v.pop()),
        )
    }

    pub(crate) fn sound_match(
        &self,
        a: &Media,
        b: &Media,
        listen: Listen,
    ) -> Result<Option<SoundMatch>> {
        if a.info.audio.is_empty() || b.info.audio.is_empty() {
            return Ok(None);
        }
        let what = match listen {
            Listen::FirstChannel => "first-matches",
            Listen::EveryChannel => "matches",
        };
        let with = format!("{what}-{}", fingerprint::media_origin(b).name);
        let key = analysis_file(a, &with);
        if let Some(found) = on_disk(&key, SoundMatch::from_bytes) {
            return Ok(found);
        }
        let found = match listen {
            Listen::FirstChannel => {
                let first = |m: &Media| sound_envelopes(m, 0).map(|e| e.into_iter().next());
                match (first(a)?, first(b)?) {
                    (Some(x), Some(y)) => vidcut_analysis::analysis::sound_match(&x, &y),
                    _ => None,
                }
            }
            Listen::EveryChannel => every_channel_match(a, b)?,
        };
        let (ext, origin) = &key;
        let _ = cache::analysis::write(origin, ext, &origin.stamp(&SoundMatch::to_bytes(found)));
        Ok(found)
    }

    pub(crate) fn voice_activity(
        &self,
        media: &Media,
        stream: u32,
        download: bool,
    ) -> Result<Arc<VoiceActivity>> {
        let plugins = crate::system::audio_plugin_scan_config(&self.prefs);
        let mix = |lanes: &[Vec<vidcut_plan::render::AudioPiece>],
                   strips: &[vidcut_plan::render::Strip],
                   rate: u32,
                   channels: u16| {
            mixed_cached(
                lanes,
                strips,
                rate,
                channels,
                &plugins,
                self.caches.render.plugin_cache(),
            )
        };
        measured(
            &self.memos.voices,
            measure_key(media, stream, DuckDetect::Speech),
            || {
                vidcut_analysis::transcribe::voice_activity(
                    media,
                    stream,
                    &vidcut_storage::models::dir(),
                    download,
                    &mix,
                )
            },
            VoiceActivity::to_bytes,
            VoiceActivity::from_bytes,
        )
    }

    pub(crate) fn subjects(
        &self,
        media: &Media,
        subject: Subject,
        look: Look,
        download: bool,
    ) -> Result<Arc<Detections>> {
        let dir = vidcut_storage::models::dir();
        vidcut_ai::subjects::get_ready(&dir, subject, look.model, download).map_err(av_error)?;
        let key = looked(vidcut_ai::subjects::name(subject, look.model), &look);
        let key = look.side.map_or(key.clone(), |s| format!("{key}-s{s}"));
        measured(
            &self.memos.subjects,
            analysis_file(media, &key),
            || {
                let decoder = self.gpu_decoding().own_decoder();
                let input = vidcut_media::decode::Input::of_media(media);
                let gpu = (decoder.as_ref(), self.gpu_acceleration());
                vidcut_ai::subjects::find(&input, subject, look, gpu, &dir)
            },
            Detections::to_bytes,
            Detections::from_bytes,
        )
    }
}

fn ungraded_picture(
    plan: &RenderPlan,
    decoding: &crate::system::GpuDecoding,
    caches: &vidcut_render::Caches,
) -> Result<(u32, u32, Vec<[f32; 3]>)> {
    let piece = plan
        .video
        .first()
        .ok_or_else(|| Error::invalid("there is no picture at the playhead"))?;
    let decoder = decoding.own_decoder();
    let size = (plan.width, plan.height);
    let finish = Finish::ungraded_cached(plan, caches);
    vidcut_export::export::still::floats_sized(
        piece,
        plan.fps,
        size,
        finish,
        decoder.as_ref(),
        caches,
    )
    .map_err(av_error)
}

impl AvEnv {
    pub(crate) fn picture_stats(&self, media: &Media) -> Result<Arc<PictureStats>> {
        let pictures = media.sequence.as_ref().map(|s| s.count);
        let key = match pictures {
            Some(n) => format!("pictures-{n}"),
            None => "pictures".to_string(),
        };
        measured(
            &self.memos.pictures,
            analysis_file(media, &key),
            || {
                let decoder = self.gpu_decoding().own_decoder();
                vidcut_analysis::analysis::picture_stats(
                    &vidcut_media::decode::Input::of_media(media),
                    pictures,
                    decoder.as_ref(),
                )
            },
            PictureStats::to_bytes,
            PictureStats::from_bytes,
        )
    }

    pub(crate) fn timeline_colors(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> vidcut_project::model::TimelineSpace {
        vidcut_plan::render::timeline_colors(p, sheet_id)
    }

    pub(crate) fn auto_balance(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
        legacy: bool,
    ) -> Result<AutoResult> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        let lock = || {
            self.caches
                .balances
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let key = (legacy, Self::plan_digest(plan)?);
        if let Some(v) = lock().get(&key) {
            return Ok(*v);
        }
        if self.heard_only {
            return Err(Error::conflict(
                "the picture changed while Auto Color read it; run it again",
            ));
        }
        let (w, h, pixels) = ungraded_picture(plan, &self.gpu_decoding(), &self.caches.render)?;
        let result = match legacy {
            true => AutoResult::Legacy(vidcut_project::auto_color::balance(pixels)),
            false => {
                let gpu = self.gpu_acceleration();
                AutoResult::Neural(
                    vidcut_render::auto_color::balance(w, h, &pixels, gpu).map_err(av_error)?,
                )
            }
        };
        lock().insert(key, result);
        Ok(result)
    }

    pub(crate) fn picked_colors(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
        places: &[[f64; 2]],
    ) -> Result<Vec<[f64; 3]>> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        if places.is_empty() {
            return Ok(Vec::new());
        }
        let lock = || {
            self.caches
                .picks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let key: crate::caches::PickKey = (
            Self::plan_digest(plan)?,
            places.iter().map(|p| p.map(f64::to_bits)).collect(),
        );
        if let Some(v) = lock().get(&key) {
            return Ok(v.clone());
        }
        if self.heard_only {
            return Err(Error::conflict(
                "the picture changed while the picker read it; pick again",
            ));
        }
        let (w, h, pixels) = ungraded_picture(plan, &self.gpu_decoding(), &self.caches.render)?;
        if w == 0 || h == 0 {
            return Err(Error::invalid("the picture has no pixels"));
        }
        let at = |v: f64, n: u32| ((v * f64::from(n)) as isize).clamp(0, n as isize - 1);
        let mut out = Vec::new();
        let mut last: Option<(usize, usize)> = None;
        let mut push_px = |x: usize, y: usize| {
            if last != Some((x, y))
                && let Some(c) = pixels.get(y * w as usize + x)
            {
                out.push(c.map(f64::from));
                last = Some((x, y));
            }
        };
        if places.len() == 1 {
            push_px(at(places[0][0], w) as usize, at(places[0][1], h) as usize);
        } else {
            for seg in places.windows(2) {
                let (x0, y0) = (at(seg[0][0], w), at(seg[0][1], h));
                let (x1, y1) = (at(seg[1][0], w), at(seg[1][1], h));
                let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
                for s in 0..=steps {
                    let t = s as f64 / steps as f64;
                    let x = (x0 as f64 + (x1 - x0) as f64 * t).round() as usize;
                    let y = (y0 as f64 + (y1 - y0) as f64 * t).round() as usize;
                    push_px(x.min(w as usize - 1), y.min(h as usize - 1));
                }
            }
        }
        if out.is_empty() {
            return Err(Error::invalid("the picture has no pixels"));
        }
        lock().insert(key, out.clone());
        Ok(out)
    }

    pub(crate) fn voice_isolation(&self, download: bool) -> Result<()> {
        vidcut_ai::isolate::get_ready(&vidcut_storage::models::dir(), download).map_err(av_error)
    }

    pub(crate) fn ai_upscaler(
        &self,
        upscaler: vidcut_project::model::Upscaler,
        download: bool,
    ) -> Result<()> {
        vidcut_ai::upscale::get_ready(&vidcut_storage::models::dir(), upscaler, download)
            .map_err(av_error)
    }

    pub(crate) fn interpolator(
        &self,
        retime: vidcut_project::model::Retime,
        download: bool,
    ) -> Result<()> {
        vidcut_ai::interpolate::get_ready(&vidcut_storage::models::dir(), retime, download)
            .map_err(av_error)
    }

    pub(crate) fn salience(
        &self,
        media: &Media,
        look: Look,
        download: bool,
    ) -> Result<Arc<Detections>> {
        let dir = vidcut_storage::models::dir();
        vidcut_ai::salience::get_ready(&dir, download).map_err(av_error)?;
        measured(
            &self.memos.subjects,
            analysis_file(media, &looked(vidcut_ai::salience::name(), &look)),
            || {
                let decoder = self.gpu_decoding().own_decoder();
                let input = vidcut_media::decode::Input::of_media(media);
                let gpu = (decoder.as_ref(), self.gpu_acceleration());
                vidcut_ai::salience::find(&input, look, gpu, &dir)
            },
            Detections::to_bytes,
            Detections::from_bytes,
        )
    }

    pub(crate) fn tracked(
        &self,
        p: &Project,
        media: &Media,
        spec: &vidcut_project::measure::PlanSpec,
        follow: vidcut_project::analysis::Follow,
        download: bool,
    ) -> Result<Arc<Tracked>> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        self.track(media, &plan, follow, download).map(|(_, v)| v)
    }

    pub(crate) fn window_flow_spec(
        &self,
        p: &Project,
        media: &[Media],
        spec: &vidcut_project::measure::PlanSpec,
        look: WindowLook,
    ) -> Result<Arc<WindowFlow>> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        self.window_flow(media, &plan, look).map(|(_, v)| v)
    }

    pub(crate) fn shake(
        &self,
        p: &Project,
        media: &[Media],
        spec: &vidcut_project::measure::PlanSpec,
        look: Shaky,
    ) -> Result<Arc<Shake>> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        let key = format!(
            "{}-{}-{}-{}-{}",
            vidcut_analysis::stabilize::name(),
            Self::plan_digest(plan)?,
            look.mode.id(),
            look.frames.0,
            look.frames.1,
        );
        let source = media.first().map(|m| m.path.clone()).unwrap_or_default();
        measured(
            &self.memos.shakes,
            analysis_of(media, &key),
            || {
                let decoder = self.gpu_decoding().own_decoder();
                vidcut_analysis::stabilize::measure(
                    plan,
                    &look,
                    decoder.as_ref(),
                    &source,
                    self.gpu_acceleration(),
                )
            },
            Shake::to_bytes,
            Shake::from_bytes,
        )
    }

    pub(crate) fn lens_distortion(
        &self,
        p: &Project,
        media: &[Media],
        spec: &vidcut_project::measure::PlanSpec,
        frame: i64,
    ) -> Result<f64> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        let key = format!(
            "{}-{}-{frame}",
            vidcut_render::lens::name(),
            Self::plan_digest(plan)?
        );
        let source = media.first().map(|m| m.path.clone()).unwrap_or_default();
        let v = measured(
            &self.memos.lens,
            analysis_of(media, &key),
            || {
                let decoder = self.gpu_decoding().own_decoder();
                vidcut_analysis::tracking::lens::measure(plan, frame, decoder.as_ref(), &source)
            },
            |d| d.to_le_bytes().to_vec(),
            |b| b.try_into().ok().map(f64::from_le_bytes),
        )?;
        Ok(*v)
    }

    pub(crate) fn subject_masks(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
        size: vidcut_project::masks::Size,
        subjects: &[Vec<vidcut_project::masks::Point>],
        download: bool,
    ) -> Result<Vec<Arc<[f32]>>> {
        let mut plan = vidcut_plan::render::spec::build(p, spec)?;
        plan.fonts = crate::present_fonts(p);
        let plan = &plan;
        if self.heard_only {
            return Err(Error::conflict(
                "the picture changed while the Magic Mask read it; click again",
            ));
        }
        vidcut_analysis::mask::gpu_checked(self.gpu_acceleration()).map_err(av_error)?;
        let dir = vidcut_storage::models::dir();
        let size = mask_size(size);
        vidcut_analysis::mask::get_ready(&dir, size, download).map_err(av_error)?;
        let piece = plan
            .video
            .first()
            .ok_or_else(|| Error::invalid("there is no picture at the playhead"))?;
        let decoder = self.gpu_decoding().own_decoder();
        let finish = Finish::ungraded_cached(plan, &self.caches.render);
        let (w, h, pixels) = vidcut_export::export::still::floats_sized(
            piece,
            plan.fps,
            (plan.width, plan.height),
            finish,
            decoder.as_ref(),
            &self.caches.render,
        )
        .map_err(av_error)?;
        let clicks: Vec<Vec<vidcut_analysis::mask::Click>> = subjects
            .iter()
            .map(|points| {
                (points.iter())
                    .map(|p| vidcut_analysis::mask::Click {
                        at: p.at,
                        positive: !p.negative,
                    })
                    .collect()
            })
            .collect();
        let found =
            vidcut_analysis::mask::find(&dir, size, (w, h, &pixels), &clicks).map_err(av_error)?;
        Ok(found.into_iter().map(|f| f.logits.into()).collect())
    }

    pub(crate) fn subject_tracks(
        &self,
        p: &Project,
        need: &vidcut_edit::editor::TrackNeed,
        each: &mut dyn FnMut(i64, Vec<Arc<[f32]>>) -> Result<()>,
    ) -> Result<()> {
        if self.heard_only {
            return Err(Error::conflict(
                "the picture changed while the Magic Mask tracked it; track again",
            ));
        }
        let mut plan = vidcut_plan::render::spec::build(p, &need.plan)?;
        plan.fonts = crate::present_fonts(p);
        vidcut_analysis::mask::gpu_checked(self.gpu_acceleration()).map_err(av_error)?;
        let dir = vidcut_storage::models::dir();
        let size = mask_size(need.size);
        vidcut_analysis::mask::get_ready(&dir, size, need.download).map_err(av_error)?;
        let decoder = self.gpu_decoding().own_decoder();
        let run = vidcut_analysis::mask::Run {
            plan: &plan,
            source: &need.source,
            at: need.at,
            backward: need.backward,
            forward: need.forward,
            decoder: decoder.as_ref(),
            clip: need.clip,
        };
        let clicks =
            |points: &[vidcut_project::masks::Point]| -> Vec<vidcut_analysis::mask::Click> {
                (points.iter())
                    .map(|p| vidcut_analysis::mask::Click {
                        at: p.at,
                        positive: !p.negative,
                    })
                    .collect()
            };
        let subjects: Vec<Vec<vidcut_analysis::mask::Click>> =
            need.subjects.iter().map(|points| clicks(points)).collect();
        let later: Vec<vidcut_analysis::mask::Later> = (need.later.iter())
            .map(|(frame, subject, points)| vidcut_analysis::mask::Later {
                frame: *frame,
                subject: *subject,
                clicks: clicks(points),
            })
            .collect();
        let mut failed = None;
        let picked = (&subjects[..], &later[..]);
        let tracked = vidcut_analysis::mask::track(&dir, size, &run, picked, |f, found| {
            let maps = found.into_iter().map(|v| v.logits.into()).collect();
            each(f, maps).map_err(|e| {
                let text = e.to_string();
                failed = Some(e);
                vidcut_media::Error::Invalid(text)
            })
        });
        match (tracked, failed) {
            (_, Some(e)) => Err(e),
            (r, None) => r.map_err(av_error),
        }
    }

    pub(crate) fn loudness(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
        history: bool,
    ) -> Result<Vec<BusLoudness>> {
        let plan = &self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::build_heard(p, spec, sources)
        })?;
        let lock = || {
            self.caches
                .loud
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let key = loud_key(plan);
        if self.heard_only
            && !history
            && let Some(l) = lock().get(&key)
        {
            return Ok(l.clone());
        }
        let plugins = crate::system::audio_plugin_scan_config(&self.prefs);
        let caches = &self.caches.render;
        let l = vidcut_analysis::loudness::buses_loudness(plan, history, &plugins, caches)
            .map_err(av_error)?;
        if !history {
            lock().insert(key, l.clone());
        }
        Ok(l)
    }

    pub(crate) fn ducking_graph(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: vidcut_project::model::TrackId,
        d: &vidcut_project::model::Duck,
        range: (i64, i64),
    ) -> Result<vidcut_project::duck::Graph> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::ducking_graph_with(
                p,
                sheet_id,
                target,
                d,
                range,
                sources,
                &|m| self.present(m),
            )
        })
    }

    pub(crate) fn measure_ducking(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: vidcut_project::model::TrackId,
        d: &vidcut_project::model::Duck,
        download: bool,
    ) -> Result<()> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::measure_ducking_with(
                p,
                sheet_id,
                target,
                d,
                sources,
                &|m| self.present(m),
                download,
            )
        })
    }

    pub(crate) fn heard_speech(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        heard: &[vidcut_project::model::TrackId],
        download: bool,
    ) -> Result<Vec<(f64, f64)>> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::heard_speech_with(p, sheet_id, heard, sources, download)
        })
    }

    pub(crate) fn silent_parts(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: vidcut_project::measure::SilentTarget,
        settings: &vidcut_project::analysis::SilenceSettings,
        speech: Option<&vidcut_project::analysis::SpeechSettings>,
        download: bool,
    ) -> Result<Vec<(i64, i64)>> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::silent_parts_with(
                p, sheet_id, target, settings, speech, sources, download,
            )
        })
    }

    pub(crate) fn quiet_edges(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        spans: &[(i64, i64)],
        reach_secs: f64,
    ) -> Result<Vec<(i64, i64)>> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::quiet_edges_with(
                p,
                sheet_id,
                spans,
                reach_secs,
                sources,
                |m, stream, span| {
                    let Ok(kept) = self.transcripts(m, stream) else {
                        return Vec::new();
                    };
                    let Some(chosen) = vidcut_edit::transcripts::read_from(&kept, m, stream) else {
                        return Vec::new();
                    };
                    let Ok(timed) = vidcut_project::transcript::spoken(&chosen.speech) else {
                        return Vec::new();
                    };
                    vidcut_project::analysis::words_in(span, &timed, m.skipped())
                        .into_iter()
                        .map(|(_, a, b)| (a, b))
                        .collect()
                },
            )
        })
    }

    pub(crate) fn transcripts(&self, media: &Media, stream: u32) -> Result<Vec<Kept>> {
        let lock = || {
            self.memos
                .transcripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let key = (fingerprint::media_origin(media), stream);
        if let Some(kept) = lock().get(&key) {
            return Ok(kept.clone());
        }
        let kept = kept_transcripts(&key.0, stream);
        lock().insert(key, kept.clone());
        Ok(kept)
    }

    pub(crate) fn remove_transcript(&self, media: &Media, stream: u32, key: &str) -> Result<()> {
        let origin = fingerprint::media_origin(media);
        let ext = transcript_ext(stream, key);
        cache::analysis::remove(&origin, &ext).map_err(|e| Error::media(e.to_string()))?;
        self.memos
            .transcripts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(origin, stream));
        Ok(())
    }

    pub(crate) fn known_voices(&self) -> Result<vidcut_project::voices::Library> {
        vidcut_storage::app_db::AppDb::load_voices()
    }

    pub(crate) fn save_known_voice(
        &self,
        voice: Option<&str>,
        name: Option<&str>,
        color: Option<String>,
        sample: vidcut_project::voices::VoiceSample,
        model: &str,
        dry_run: bool,
    ) -> Result<(vidcut_project::voices::KnownVoice, bool, PathBuf)> {
        let path = vidcut_storage::app_db::path();
        let (saved, created) = vidcut_storage::app_db::AppDb::change_voices(dry_run, |lib| {
            lib.enroll(voice, name, color, sample, model)
        })?;
        Ok((saved, created, path))
    }

    pub(crate) fn voice_signatures(
        &self,
        p: &Project,
        media: &Media,
        stream: u32,
        spec: &vidcut_project::measure::PlanSpec,
        speech: &Speech,
        download: bool,
    ) -> Result<std::collections::BTreeMap<u32, vidcut_project::voices::Signature>> {
        if !speech.signatures.is_empty()
            && speech
                .signatures
                .values()
                .all(|s| s.model == vidcut_project::voices::MODEL)
        {
            return Ok(speech.signatures.clone());
        }
        let plan = &vidcut_plan::render::spec::build(p, spec)?;
        let spans = vidcut_project::voices::speaker_spans(&speech.said);
        if spans.is_empty() {
            return Ok(Default::default());
        }
        let sha = &vidcut_project::catalog::WESPEAKER_ONNX.sha256[..8];
        let digest = vidcut_project::fingerprint::digest(
            &rmp_serde::to_vec_named(&spans).unwrap_or_default(),
        );
        let tag = format!("voices-{stream}-{sha}-{}", &digest[..16]);
        let key = analysis_file(media, &tag);
        let mem_key = format!("{}-{tag}", key.1.name);
        if let Some(cached) = self
            .caches
            .voice_sigs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&mem_key)
            .cloned()
        {
            return Ok(cached);
        }
        if let Some(cached) = on_disk(&key, |raw| {
            rmp_serde::from_slice::<crate::caches::VoiceSigs>(raw).ok()
        }) {
            self.caches
                .voice_sigs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mem_key, cached.clone());
            return Ok(cached);
        }
        let plugins = crate::system::audio_plugin_scan_config(&self.prefs);
        let mix = |lanes: &[Vec<vidcut_plan::render::AudioPiece>],
                   strips: &[vidcut_plan::render::Strip],
                   rate: u32,
                   channels: u16| {
            mixed_cached(
                lanes,
                strips,
                rate,
                channels,
                &plugins,
                self.caches.render.plugin_cache(),
            )
        };
        let extracted = vidcut_analysis::voices::extract_from_plan(
            &vidcut_storage::models::dir(),
            plan,
            speech,
            &mix,
            download,
        )
        .map_err(av_error)?;
        if let Ok(raw) = rmp_serde::to_vec_named(&extracted) {
            let _ = cache::analysis::write(&key.1, &key.0, &key.1.stamp(&raw));
        }
        self.caches
            .voice_sigs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mem_key, extracted.clone());
        Ok(extracted)
    }

    pub(crate) fn voice_span_signature(
        &self,
        p: &Project,
        (_media, _stream): (&Media, u32),
        spec: &vidcut_project::measure::PlanSpec,
        (start, end): (f64, f64),
        download: bool,
    ) -> Result<vidcut_project::voices::Signature> {
        let plan = &vidcut_plan::render::spec::build(p, spec)?;
        let plugins = crate::system::audio_plugin_scan_config(&self.prefs);
        let mix = |lanes: &[Vec<vidcut_plan::render::AudioPiece>],
                   strips: &[vidcut_plan::render::Strip],
                   rate: u32,
                   channels: u16| {
            mixed_cached(
                lanes,
                strips,
                rate,
                channels,
                &plugins,
                self.caches.render.plugin_cache(),
            )
        };
        vidcut_analysis::voices::extract_span_from_plan(
            &vidcut_storage::models::dir(),
            plan,
            start,
            end,
            &mix,
            download,
        )
        .map_err(av_error)
    }
}

pub(crate) fn mask_made(
    p: &Project,
    env: &AvEnv,
    need: &vidcut_edit::editor::MaskNeed,
) -> Result<()> {
    let points: Vec<Vec<vidcut_project::masks::Point>> =
        need.subjects.iter().map(|(_, p)| p.clone()).collect();
    let prepared = vidcut_edit::editor::prepared_for_plan(p, &need.plan, None);
    let maps = env.subject_masks(&prepared, &need.plan, need.size, &points, need.download)?;
    for ((name, _), map) in need.subjects.iter().zip(maps) {
        env.caches.render.put_mask(name, map);
    }
    Ok(())
}

pub(crate) fn mask_tracked(
    p: &Project,
    env: &AvEnv,
    need: &vidcut_edit::editor::TrackNeed,
) -> Result<()> {
    if need
        .names
        .iter()
        .all(|(_, _, name)| env.caches.render.get_mask(name).is_some())
    {
        return Ok(());
    }
    let prepared = vidcut_edit::editor::prepared_for_plan(p, &need.plan, need.widen);
    env.subject_tracks(&prepared, need, &mut |f, maps| {
        for (_, k, name) in need.names.iter().filter(|v| v.0 == f) {
            if let Some(map) = maps.get(*k) {
                env.caches.render.put_mask(name, map.clone());
            }
        }
        Ok(())
    })
}

impl AvEnv {
    pub(crate) fn load_powergrades(&self) -> Result<vidcut_project::model::PowerGrades> {
        vidcut_storage::app_db::AppDb::load_powergrades()
    }

    pub(crate) fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        dry_run: bool,
    ) -> Result<GeneratedProxy> {
        let v = media.info.video.as_ref().ok_or_else(|| {
            Error::invalid(format!("{} has no picture to make a proxy of", media.id))
        })?;
        let (w, h) = v.display_size();
        let (w, h) = proxy_size(w, h, longest);
        let origin = vidcut_media::files::proxy_origin(media);
        let file_name = |codec: &str| format!("{}-{w}x{h}-{codec}.mkv", origin.name);
        let name = |codec: &str| cache::proxy_path(dir, &file_name(codec));
        let prefs = &*self.prefs;
        let (gpu, decoding) = (
            prefs.gpu.acceleration,
            prefs.gpu.acceleration && prefs.gpu.decoding,
        );
        let encoders = codec
            .and_then(proxy_codec)
            .map(|c| proxy_encoders(c, gpu, decoding))
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| proxy_encoders(prefs.proxies.codec, gpu, decoding));
        let first = encoders.first().map_or("h264", |e| e.codec);
        let made = || {
            self.caches
                .made_with
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let planned = encoders
            .iter()
            .map(|e| e.codec)
            .find(|&c| made().contains(&name(c)))
            .unwrap_or(first);
        let mut path = name(planned);
        let mut codec = planned;
        let mut made_with = None;
        let mut copies = None;
        if !dry_run
            && path.is_file()
            && vidcut_export::proxy::origin(&path).as_deref() == Some(&*origin.text)
        {
            (made_with, copies) = made().remove(&path).map(|(_, made)| made).unzip();
            cache::reuse_proxy(&path);
        } else if !dry_run {
            let Some(prepared) = cache::prepare_proxy(dir, &file_name(planned))
                .map_err(|e| Error::media(e.to_string()))?
            else {
                return Err(no_room(dir));
            };
            path = prepared;
            let total = Some((v.duration * v.fps.as_f64()).round().max(0.0) as u64);
            let decoder = self.gpu_decoding().own_decoder();
            let written = vidcut_export::proxy::write(
                &vidcut_media::decode::Input::of_media(media),
                w,
                h,
                &path,
                total,
                &encoders,
                decoder.as_ref(),
                &origin.text,
                media.color_space,
            )
            .map_err(av_error)?;
            let went = written
                .went
                .and_then(vidcut_media::route::Went::label)
                .map_or(String::new(), |w| format!(", {w}"));
            let how = format!(
                "decoded on the {}{went}, {}",
                written
                    .decoder
                    .map_or("CPU".into(), |k| format!("GPU ({})", k.label())),
                written.encoder.label()
            );
            codec = written.encoder.codec;
            let Some(finished) = cache::finish_proxy(dir, &path, &file_name(codec))
                .map_err(|e| Error::media(e.to_string()))?
            else {
                return Err(no_room(dir));
            };
            path = finished;
            made().insert(path.clone(), (how.clone(), written.copies));
            made_with = Some(how);
            copies = Some(written.copies);
        }
        Ok(GeneratedProxy {
            path,
            width: w,
            height: h,
            codec: codec.into(),
            made_with,
            copies,
        })
    }
}

pub(crate) enum NeedValue {
    Transcript {
        step: usize,
        spec: vidcut_project::measure::PlanSpec,
        asked: Asked,
        sound_key: String,
        speech: Arc<Speech>,
    },
    FileTranscripts {
        step: usize,
        files: Vec<(MediaId, u32, vidcut_project::measure::PlanSpec)>,
        asked: Asked,
        sound_key: String,
        speeches: Vec<Arc<Speech>>,
    },
    HeardSpeech {
        step: usize,
        sheet_id: SheetId,
        tracks: Vec<vidcut_project::model::TrackId>,
        download: bool,
        spans: Vec<(f64, f64)>,
    },
    VoiceSignatures {
        step: usize,
        media: MediaId,
        stream: u32,
        spec: vidcut_project::measure::PlanSpec,
        download: bool,
        signatures: Result<std::collections::BTreeMap<u32, vidcut_project::voices::Signature>>,
    },
    SaveKnownVoice {
        step: usize,
        voice: Option<String>,
        name: Option<String>,
        color: Option<String>,
        sample: vidcut_project::voices::VoiceSample,
        model: String,
        dry_run: bool,
        res: Result<(vidcut_project::voices::KnownVoice, bool, PathBuf)>,
        updated_lib: Option<vidcut_project::voices::Library>,
    },
    VoiceSpanSignature {
        step: usize,
        media: MediaId,
        stream: u32,
        spec: vidcut_project::measure::PlanSpec,
        span: (f64, f64),
        download: bool,
        res: Result<vidcut_project::voices::Signature>,
    },
    Loudness {
        step: usize,
        spec: vidcut_project::measure::PlanSpec,
        history: bool,
        res: Result<Vec<BusLoudness>>,
    },
    DuckingGraph {
        step: usize,
        sheet_id: SheetId,
        target: vidcut_project::model::TrackId,
        duck: vidcut_project::model::Duck,
        range: (i64, i64),
        res: Result<vidcut_project::duck::Graph>,
    },
    MeasureDucking {
        step: usize,
        sheet_id: SheetId,
        target: vidcut_project::model::TrackId,
        duck: vidcut_project::model::Duck,
        download: bool,
        res: Result<()>,
    },
    SilentParts {
        step: usize,
        sheet_id: SheetId,
        target: vidcut_project::measure::SilentTarget,
        settings: vidcut_project::analysis::SilenceSettings,
        speech: Option<vidcut_project::analysis::SpeechSettings>,
        download: bool,
        res: Result<Vec<(i64, i64)>>,
    },
    QuietEdges {
        step: usize,
        sheet_id: SheetId,
        spans: Vec<(i64, i64)>,
        reach_secs: f64,
        res: Result<Vec<(i64, i64)>>,
    },
    SoundMatch {
        a: vidcut_edit::editor::PresentKey,
        b: vidcut_edit::editor::PresentKey,
        listen: Listen,
        res: Result<Option<SoundMatch>>,
    },
    SmartSwitchEnvelope {
        media: vidcut_edit::editor::PresentKey,
        stream: u32,
        better: bool,
        res: Result<Arc<SoundEnvelope>>,
    },
    PictureStats {
        media: vidcut_edit::editor::PresentKey,
        res: Result<Arc<PictureStats>>,
    },
    AutoBalance {
        step: usize,
        spec: vidcut_project::measure::PlanSpec,
        legacy: bool,
        res: Result<AutoResult>,
    },
    PickedColors {
        step: usize,
        spec: vidcut_project::measure::PlanSpec,
        places: Vec<[f64; 2]>,
        res: Result<Vec<[f64; 3]>>,
    },
    VoiceIsolation {
        download: bool,
        res: Result<()>,
    },
    AiUpscaler {
        upscaler: vidcut_project::model::Upscaler,
        download: bool,
        res: Result<()>,
    },
    Interpolator {
        retime: vidcut_project::model::Retime,
        download: bool,
        res: Result<()>,
    },
    Subjects {
        media: vidcut_edit::editor::PresentKey,
        subject: Subject,
        look: Look,
        download: bool,
        res: Result<Arc<Detections>>,
    },
    Salience {
        media: vidcut_edit::editor::PresentKey,
        look: Look,
        download: bool,
        res: Result<Arc<Detections>>,
    },
    Tracked {
        step: usize,
        media: vidcut_edit::editor::PresentKey,
        spec: vidcut_project::measure::PlanSpec,
        follow: vidcut_project::analysis::Follow,
        download: bool,
        res: Result<Arc<Tracked>>,
    },
    Shake {
        step: usize,
        media: Vec<vidcut_edit::editor::PresentKey>,
        spec: vidcut_project::measure::PlanSpec,
        look: Shaky,
        res: Result<Arc<Shake>>,
    },
    LensDistortion {
        step: usize,
        media: Vec<vidcut_edit::editor::PresentKey>,
        spec: vidcut_project::measure::PlanSpec,
        frame: i64,
        res: Result<f64>,
    },
    WindowFlow {
        step: usize,
        media: Vec<vidcut_edit::editor::PresentKey>,
        spec: vidcut_project::measure::PlanSpec,
        look: WindowLook,
        res: Result<Arc<WindowFlow>>,
    },
    SubjectMasks {
        step: usize,
        spec: vidcut_project::measure::PlanSpec,
        size: vidcut_project::masks::Size,
        subjects: Vec<Vec<vidcut_project::masks::Point>>,
        download: bool,
        res: Result<Vec<Arc<[f32]>>>,
    },
    SubjectTracks {
        step: usize,
        need: vidcut_edit::editor::TrackNeed,
        res: Result<Vec<String>>,
    },
    GeneratedProxy {
        step: usize,
        media: MediaId,
        present: vidcut_edit::editor::PresentKey,
        color_space: vidcut_project::model::ColorSpace,
        longest: u32,
        codec: Option<String>,
        dir: PathBuf,
        dry_run: bool,
        res: Result<GeneratedProxy>,
    },
    Voiceover {
        step: usize,
        res: Result<vidcut_edit::editor::RecordedVoiceover>,
    },
}

impl NeedValue {
    pub(crate) fn error_message(&self) -> Option<&str> {
        fn err_msg<T>(r: &Result<T>) -> Option<&str> {
            r.as_ref().err().map(|e| e.message.as_str())
        }
        match self {
            Self::Transcript { .. } | Self::FileTranscripts { .. } | Self::HeardSpeech { .. } => {
                None
            }
            Self::VoiceSignatures { signatures, .. } => err_msg(signatures),
            Self::SaveKnownVoice { res, .. } => err_msg(res),
            Self::VoiceSpanSignature { res, .. } => err_msg(res),
            Self::Loudness { res, .. } => err_msg(res),
            Self::DuckingGraph { res, .. } => err_msg(res),
            Self::MeasureDucking { res, .. } => err_msg(res),
            Self::SilentParts { res, .. } => err_msg(res),
            Self::QuietEdges { res, .. } => err_msg(res),
            Self::SoundMatch { res, .. } => err_msg(res),
            Self::SmartSwitchEnvelope { res, .. } => err_msg(res),
            Self::PictureStats { res, .. } => err_msg(res),
            Self::AutoBalance { res, .. } => err_msg(res),
            Self::PickedColors { res, .. } => err_msg(res),
            Self::VoiceIsolation { res, .. } => err_msg(res),
            Self::AiUpscaler { res, .. } => err_msg(res),
            Self::Interpolator { res, .. } => err_msg(res),
            Self::Subjects { res, .. } => err_msg(res),
            Self::Salience { res, .. } => err_msg(res),
            Self::Tracked { res, .. } => err_msg(res),
            Self::Shake { res, .. } => err_msg(res),
            Self::LensDistortion { res, .. } => err_msg(res),
            Self::WindowFlow { res, .. } => err_msg(res),
            Self::SubjectMasks { res, .. } => err_msg(res),
            Self::SubjectTracks { res, .. } => err_msg(res),
            Self::GeneratedProxy { res, .. } => err_msg(res),
            Self::Voiceover { res, .. } => err_msg(res),
        }
    }

    pub(crate) fn kept(&self, e: Error) -> Error {
        match self {
            Self::Voiceover { res: Ok(r), .. } => r.kept(e),
            _ => e,
        }
    }

    pub(crate) fn insert_into(self, known: &mut vidcut_edit::editor::KnownValues) {
        match self {
            Self::Transcript {
                step,
                spec,
                asked,
                sound_key,
                speech,
            } => {
                known
                    .transcripts
                    .push(vidcut_edit::editor::KnownTranscript {
                        step,
                        spec,
                        asked,
                        sound_key,
                        speech,
                    });
            }
            Self::FileTranscripts {
                step,
                files,
                asked,
                sound_key,
                speeches,
            } => {
                known
                    .file_transcripts
                    .push(vidcut_edit::editor::KnownFileTranscripts {
                        step,
                        files,
                        asked,
                        sound_key,
                        speeches,
                    });
            }
            Self::HeardSpeech {
                step,
                sheet_id,
                tracks,
                download,
                spans,
            } => {
                known
                    .heard_speech
                    .push(vidcut_edit::editor::KnownHeardSpeech {
                        step,
                        sheet_id,
                        tracks,
                        download,
                        spans,
                    });
            }
            Self::VoiceSignatures {
                step,
                media,
                stream,
                spec,
                download,
                signatures,
            } => {
                known
                    .voice_signatures
                    .push(vidcut_edit::editor::KnownVoiceSignatures {
                        step,
                        media,
                        stream,
                        spec,
                        download,
                        signatures,
                    });
            }
            Self::SaveKnownVoice {
                step,
                voice,
                name,
                color,
                sample,
                model,
                dry_run,
                res,
                updated_lib,
            } => {
                if let Some(lib) = updated_lib {
                    known.known_voices = Some(Ok(lib));
                }
                known
                    .saved_voices
                    .push((step, voice, name, color, sample, model, dry_run, res));
            }
            Self::VoiceSpanSignature {
                step,
                media,
                stream,
                spec,
                span,
                download,
                res,
            } => {
                known
                    .voice_span_signatures
                    .push((step, media, stream, spec, span, download, res));
            }
            Self::Loudness {
                step,
                spec,
                history,
                res,
            } => {
                known.loudness.push((step, spec, history, res));
            }
            Self::DuckingGraph {
                step,
                sheet_id,
                target,
                duck,
                range,
                res,
            } => {
                known
                    .ducking_graphs
                    .push((step, sheet_id, target, duck, range, res));
            }
            Self::MeasureDucking {
                step,
                sheet_id,
                target,
                duck,
                download,
                res,
            } => {
                known
                    .measured_ducking
                    .push((step, sheet_id, target, duck, download, res));
            }
            Self::SilentParts {
                step,
                sheet_id,
                target,
                settings,
                speech,
                download,
                res,
            } => {
                known
                    .silent_parts
                    .push((step, sheet_id, target, settings, speech, download, res));
            }
            Self::QuietEdges {
                step,
                sheet_id,
                spans,
                reach_secs,
                res,
            } => {
                known
                    .quiet_edges
                    .push((step, sheet_id, spans, reach_secs, res));
            }
            Self::SoundMatch { a, b, listen, res } => {
                known.sound_matches.push((a, b, listen, res));
            }
            Self::SmartSwitchEnvelope {
                media,
                stream,
                better,
                res,
            } => {
                known
                    .smart_switch_envelopes
                    .push((media, stream, better, res));
            }
            Self::PictureStats { media, res } => {
                known.picture_stats.push((media, res));
            }
            Self::AutoBalance {
                step,
                spec,
                legacy,
                res,
            } => {
                known.auto_balances.push((step, spec, legacy, res));
            }
            Self::PickedColors {
                step,
                spec,
                places,
                res,
            } => {
                known.picked_colors.push((step, spec, places, res));
            }
            Self::VoiceIsolation { download, res } => {
                known.voice_isolation.push((download, res));
            }
            Self::AiUpscaler {
                upscaler,
                download,
                res,
            } => {
                known.ai_upscalers.push((upscaler, download, res));
            }
            Self::Interpolator {
                retime,
                download,
                res,
            } => {
                known.interpolators.push((retime, download, res));
            }
            Self::Subjects {
                media,
                subject,
                look,
                download,
                res,
            } => {
                known.subjects.push((media, subject, look, download, res));
            }
            Self::Salience {
                media,
                look,
                download,
                res,
            } => {
                known.salience.push((media, look, download, res));
            }
            Self::Tracked {
                step,
                media,
                spec,
                follow,
                download,
                res,
            } => {
                known
                    .tracked
                    .push((step, media, spec, follow, download, res));
            }
            Self::Shake {
                step,
                media,
                spec,
                look,
                res,
            } => {
                known.shakes.push((step, media, spec, look, res));
            }
            Self::LensDistortion {
                step,
                media,
                spec,
                frame,
                res,
            } => {
                known.lens_distortions.push((step, media, spec, frame, res));
            }
            Self::WindowFlow {
                step,
                media,
                spec,
                look,
                res,
            } => {
                known.window_flows.push((step, media, spec, look, res));
            }
            Self::SubjectMasks {
                step,
                spec,
                size,
                subjects,
                download,
                res,
            } => {
                known
                    .subject_masks
                    .push((step, spec, size, subjects, download, res));
            }
            Self::SubjectTracks { step, need, res } => {
                known.subject_tracks.push((step, need, res));
            }
            Self::GeneratedProxy {
                step,
                media,
                present,
                color_space,
                longest,
                codec,
                dir,
                dry_run,
                res,
            } => {
                known.generated_proxies.push((
                    (step, media, present, color_space),
                    (longest, codec, dir, dry_run),
                    res,
                ));
            }
            Self::Voiceover { step, res } => known.voiceovers.push((step, res)),
        }
    }
}

fn plans_sound_key(plans: &[RenderPlan], asked: &Asked) -> String {
    plans
        .iter()
        .map(|p| heard_key(p, asked))
        .collect::<Vec<_>>()
        .join(" ")
}

fn fetch_one_transcript(
    plan: &RenderPlan,
    asked: &Asked,
    gpu: bool,
    plugins: &vidcut_plugins::ScanConfig,
    caches: &crate::caches::EngineCaches,
) -> Result<(String, Arc<Speech>)> {
    let key = heard_key(plan, asked);
    if !asked.model.paid()
        && let Some(s) = caches
            .heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
    {
        return Ok((key, s.clone()));
    }
    let models = vidcut_storage::models::dir();
    let mix = |lanes: &[Vec<vidcut_plan::render::AudioPiece>],
               strips: &[vidcut_plan::render::Strip],
               rate: u32,
               channels: u16| {
        mixed_cached(
            lanes,
            strips,
            rate,
            channels,
            plugins,
            caches.render.plugin_cache(),
        )
    };
    let speech = vidcut_analysis::transcribe::transcribe(
        plan,
        asked,
        &speech_options(asked, gpu, &models)?,
        &mix,
    )
    .map_err(av_error)?;
    let speech = Arc::new(speech);
    if !asked.model.paid() {
        caches
            .heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone(), speech.clone());
    }
    Ok((key, speech))
}

pub(crate) fn fetch_need(
    need: vidcut_edit::editor::Need,
    prefs: &Arc<vidcut_settings::preferences::Preferences>,
    caches: &Arc<crate::caches::EngineCaches>,
) -> Result<NeedValue> {
    match need {
        vidcut_edit::editor::Need::Transcribe {
            step,
            project,
            spec,
            asked,
        } => {
            let plan = vidcut_plan::render::spec::build(&project, &spec)?;
            let plugins = crate::system::audio_plugin_scan_config(prefs);
            let (sound_key, speech) =
                fetch_one_transcript(&plan, &asked, prefs.gpu.acceleration, &plugins, caches)?;
            Ok(NeedValue::Transcript {
                step,
                spec: *spec,
                asked,
                sound_key,
                speech,
            })
        }
        vidcut_edit::editor::Need::TranscribeFiles {
            step,
            project,
            files,
            asked,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let before_stamps: Vec<Option<(u64, i64)>> = files
                .iter()
                .map(|(id, _, _)| {
                    project
                        .media(*id)
                        .and_then(|m| vidcut_media::files::stamp(&m.path))
                })
                .collect();
            let plans: Vec<RenderPlan> = files
                .iter()
                .map(|(_, _, spec)| vidcut_plan::render::spec::build(&project, spec))
                .collect::<Result<_>>()?;
            let sound_key = plans_sound_key(&plans, &asked);
            let speeches = if !asked.model.paid() || asked.model_file.is_some() {
                plans
                    .iter()
                    .enumerate()
                    .map(|(i, plan)| {
                        let plugins = crate::system::audio_plugin_scan_config(prefs);
                        let (_, s) = fetch_one_transcript(
                            plan,
                            &asked,
                            prefs.gpu.acceleration,
                            &plugins,
                            caches,
                        )?;
                        vidcut_project::transcript::spoken(&s).map_err(Error::invalid)?;
                        let (id, stream, _) = &files[i];
                        if let Some(m) = project.media(*id)
                            && before_stamps[i].is_some()
                            && vidcut_media::files::stamp(&m.path) == before_stamps[i]
                        {
                            keep_transcript(&env.memos, m, *stream, s.clone())?;
                        }
                        Ok(s)
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                let refs: Vec<&RenderPlan> = plans.iter().collect();
                let plugins = crate::system::audio_plugin_scan_config(prefs);
                let mix = |lanes: &[Vec<vidcut_plan::render::AudioPiece>],
                           strips: &[vidcut_plan::render::Strip],
                           rate: u32,
                           channels: u16| {
                    mixed_cached(
                        lanes,
                        strips,
                        rate,
                        channels,
                        &plugins,
                        caches.render.plugin_cache(),
                    )
                };
                let models = vidcut_storage::models::dir();
                let raw = vidcut_analysis::transcribe::transcribe_files(
                    &refs,
                    &asked,
                    &speech_options(&asked, prefs.gpu.acceleration, &models)?,
                    &mix,
                )
                .map_err(av_error)?;
                raw.into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let s = Arc::new(s);
                        vidcut_project::transcript::spoken(&s).map_err(Error::invalid)?;
                        let (id, stream, _) = &files[i];
                        if let Some(m) = project.media(*id)
                            && before_stamps[i].is_some()
                            && vidcut_media::files::stamp(&m.path) == before_stamps[i]
                        {
                            keep_transcript(&env.memos, m, *stream, s.clone())?;
                        }
                        Ok(s)
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            Ok(NeedValue::FileTranscripts {
                step,
                files,
                asked,
                sound_key,
                speeches,
            })
        }
        vidcut_edit::editor::Need::HeardSpeech {
            step,
            project,
            sheet_id,
            tracks,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let spans = env.heard_speech(&project, &sheet_id, &tracks, download)?;
            Ok(NeedValue::HeardSpeech {
                step,
                sheet_id,
                tracks,
                download,
                spans,
            })
        }
        vidcut_edit::editor::Need::VoiceSignatures {
            step,
            project,
            media,
            stream,
            spec,
            speech,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let signatures =
                env.voice_signatures(&project, &media, stream, &spec, &speech, download);
            Ok(NeedValue::VoiceSignatures {
                step,
                media: media.id,
                stream,
                spec: *spec,
                download,
                signatures,
            })
        }
        vidcut_edit::editor::Need::SaveKnownVoice {
            step,
            voice,
            name,
            color,
            sample,
            model,
            dry_run,
        } => {
            let path = vidcut_storage::app_db::path();
            let (res, updated_lib) =
                match vidcut_storage::app_db::AppDb::change_voices(true, |lib| {
                    let (saved, created) = lib.enroll(
                        voice.as_deref(),
                        name.as_deref(),
                        color.clone(),
                        sample.clone(),
                        &model,
                    )?;
                    Ok((saved, created, lib.clone()))
                }) {
                    Ok((saved, created, lib)) => (Ok((saved, created, path)), Some(lib)),
                    Err(e) => (Err(e), None),
                };
            Ok(NeedValue::SaveKnownVoice {
                step,
                voice,
                name,
                color,
                sample,
                model,
                dry_run,
                res,
                updated_lib,
            })
        }
        vidcut_edit::editor::Need::VoiceSpanSignature {
            step,
            project,
            media,
            stream,
            spec,
            span,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.voice_span_signature(&project, (&media, stream), &spec, span, download);
            Ok(NeedValue::VoiceSpanSignature {
                step,
                media: media.id,
                stream,
                spec: *spec,
                span,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Loudness {
            step,
            project,
            spec,
            history,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.loudness(&project, &spec, history);
            Ok(NeedValue::Loudness {
                step,
                spec: *spec,
                history,
                res,
            })
        }
        vidcut_edit::editor::Need::DuckingGraph {
            step,
            project,
            sheet_id,
            target,
            duck,
            range,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.ducking_graph(&project, &sheet_id, target, &duck, range);
            Ok(NeedValue::DuckingGraph {
                step,
                sheet_id,
                target,
                duck,
                range,
                res,
            })
        }
        vidcut_edit::editor::Need::MeasureDucking {
            step,
            project,
            sheet_id,
            target,
            duck,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.measure_ducking(&project, &sheet_id, target, &duck, download);
            Ok(NeedValue::MeasureDucking {
                step,
                sheet_id,
                target,
                duck,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::SilentParts {
            step,
            project,
            sheet_id,
            target,
            settings,
            speech,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.silent_parts(
                &project,
                &sheet_id,
                target,
                &settings,
                speech.as_ref(),
                download,
            );
            Ok(NeedValue::SilentParts {
                step,
                sheet_id,
                target,
                settings,
                speech,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::QuietEdges {
            step,
            project,
            sheet_id,
            spans,
            reach_secs,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.quiet_edges(&project, &sheet_id, &spans, reach_secs);
            Ok(NeedValue::QuietEdges {
                step,
                sheet_id,
                spans,
                reach_secs,
                res,
            })
        }
        vidcut_edit::editor::Need::SoundMatch { a, b, listen } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key_a = vidcut_edit::editor::present_key(&a);
            let key_b = vidcut_edit::editor::present_key(&b);
            let res = env.sound_match(&a, &b, listen);
            Ok(NeedValue::SoundMatch {
                a: key_a,
                b: key_b,
                listen,
                res,
            })
        }
        vidcut_edit::editor::Need::SmartSwitchEnvelope {
            media,
            stream,
            better,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.smart_switch_envelope(&media, stream, better);
            Ok(NeedValue::SmartSwitchEnvelope {
                media: key,
                stream,
                better,
                res,
            })
        }
        vidcut_edit::editor::Need::PictureStats { media } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.picture_stats(&media);
            Ok(NeedValue::PictureStats { media: key, res })
        }
        vidcut_edit::editor::Need::AutoBalance {
            step,
            project,
            spec,
            legacy,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.auto_balance(&project, &spec, legacy);
            Ok(NeedValue::AutoBalance {
                step,
                spec: *spec,
                legacy,
                res,
            })
        }
        vidcut_edit::editor::Need::PickedColors {
            step,
            project,
            spec,
            places,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.picked_colors(&project, &spec, &places);
            Ok(NeedValue::PickedColors {
                step,
                spec: *spec,
                places,
                res,
            })
        }
        vidcut_edit::editor::Need::VoiceIsolation { download } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.voice_isolation(download);
            Ok(NeedValue::VoiceIsolation { download, res })
        }
        vidcut_edit::editor::Need::AiUpscaler { upscaler, download } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.ai_upscaler(upscaler, download);
            Ok(NeedValue::AiUpscaler {
                upscaler,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Interpolator { retime, download } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.interpolator(retime, download);
            Ok(NeedValue::Interpolator {
                retime,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Subjects {
            media,
            subject,
            look,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.subjects(&media, subject, look, download);
            Ok(NeedValue::Subjects {
                media: key,
                subject,
                look,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Salience {
            media,
            look,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.salience(&media, look, download);
            Ok(NeedValue::Salience {
                media: key,
                look,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Tracked {
            step,
            project,
            media,
            spec,
            follow,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.tracked(&project, &media, &spec, follow.clone(), download);
            Ok(NeedValue::Tracked {
                step,
                media: key,
                spec: *spec,
                follow,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::Shake {
            step,
            project,
            media,
            spec,
            look,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
            let res = env.shake(&project, &media, &spec, look);
            Ok(NeedValue::Shake {
                step,
                media: keys,
                spec: *spec,
                look,
                res,
            })
        }
        vidcut_edit::editor::Need::LensDistortion {
            step,
            project,
            media,
            spec,
            frame,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
            let res = env.lens_distortion(&project, &media, &spec, frame);
            Ok(NeedValue::LensDistortion {
                step,
                media: keys,
                spec: *spec,
                frame,
                res,
            })
        }
        vidcut_edit::editor::Need::WindowFlow {
            step,
            project,
            media,
            spec,
            look,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
            let res = env.window_flow_spec(&project, &media, &spec, look.clone());
            Ok(NeedValue::WindowFlow {
                step,
                media: keys,
                spec: *spec,
                look,
                res,
            })
        }
        vidcut_edit::editor::Need::SubjectMasks {
            step,
            project,
            spec,
            size,
            subjects,
            download,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let res = env.subject_masks(&project, &spec, size, &subjects, download);
            Ok(NeedValue::SubjectMasks {
                step,
                spec: *spec,
                size,
                subjects,
                download,
                res,
            })
        }
        vidcut_edit::editor::Need::SubjectTracks {
            step,
            project,
            need,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let mut written = Vec::new();
            let res = env
                .subject_tracks(&project, &need, &mut |f, maps| {
                    for (_, k, name) in need.names.iter().filter(|v| v.0 == f) {
                        if let Some(map) = maps.get(*k) {
                            env.caches.render.put_mask(name, map.clone());
                            written.push(name.clone());
                        }
                    }
                    Ok(())
                })
                .map(|()| written);
            Ok(NeedValue::SubjectTracks {
                step,
                need: *need,
                res,
            })
        }
        vidcut_edit::editor::Need::GenerateProxy {
            step,
            media,
            longest,
            codec,
            dir,
            dry_run,
        } => {
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let present = vidcut_edit::editor::present_key(&media);
            let color_space = media.color_space;
            let res = env.generate_proxy(&media, longest, codec.as_deref(), &dir, dry_run);
            Ok(NeedValue::GeneratedProxy {
                step,
                media: media.id,
                present,
                color_space,
                longest,
                codec,
                dir,
                dry_run,
                res,
            })
        }
        other => Err(Error::internal(format!(
            "unexpected background need: {other:?}"
        ))),
    }
}

pub(crate) fn fetch_sync_need(
    need: vidcut_edit::editor::Need,
    env: &AvEnv,
    known: &mut vidcut_edit::editor::KnownValues,
) -> Result<()> {
    use vidcut_edit::editor::Need;
    match need {
        Need::Probe { path, rate } => {
            let res = match rate {
                Some(r) => env.probe_sequence(&path, r),
                None => env.probe(&path),
            };
            known.probes.insert((path, rate), res);
        }
        Need::ProbeMany { items } => {
            for (path, rate) in items {
                let res = match rate {
                    Some(r) => env.probe_sequence(&path, r),
                    None => env.probe(&path),
                };
                known.probes.insert((path, rate), res);
            }
        }
        Need::FindFiles { dirs, names } => {
            let set: HashSet<OsString> = names.iter().cloned().collect();
            let found = env.find_files(&dirs, &set);
            known.found_files.push((dirs, names, found));
        }
        Need::ReadFolder { path } => {
            let res = env.read_folder(&path);
            known.folders.insert(path, res);
        }
        Need::MediaDetails { media } => {
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.media_details(&media);
            known.media_details.insert(key, res);
        }
        Need::ReadFile { path } => {
            let res = env.read_file(&path);
            known.files.insert(path, res);
        }
        Need::ReadBrawSidecar { path, base } => {
            let res = vidcut_media::decode::braw::read_braw_sidecar(&path, &base);
            known.braw_sidecars.insert(path, res);
        }
        Need::Exists { path } => {
            let ok = env.exists(&path);
            known.exists.insert(path, ok);
        }
        Need::ProxyFile { dir, file } => {
            let path = cache::proxy_path(&dir, &file);
            let ok = path.is_file();
            known.proxy_files.insert((dir, file), (path, ok));
        }
        Need::IsDir { path } => {
            let ok = path.is_dir();
            known.is_dir.insert(path, ok);
        }
        Need::PowerGrades => {
            known.powergrades = Some(env.load_powergrades());
        }
        Need::GenerateProxy {
            step,
            media,
            longest,
            codec,
            dir,
            dry_run: true,
        } => {
            let present = vidcut_edit::editor::present_key(&media);
            let color_space = media.color_space;
            let res = env.generate_proxy(&media, longest, codec.as_deref(), &dir, true);
            known.generated_proxies.push((
                (step, media.id, present, color_space),
                (longest, codec, dir, true),
                res,
            ));
        }
        Need::Present { media } => {
            for m in media {
                let ok = env.present(&m);
                known
                    .present
                    .insert(vidcut_edit::editor::present_key(&m), ok);
            }
        }
        Need::OpenTimeline {
            step,
            path,
            unpack,
            write,
        } => {
            let res = env.open_timeline(&path, unpack.as_deref(), false);
            known.timelines.push((step, path, unpack, write, res));
        }
        Need::ParseOtio {
            text,
            base,
            as_compound_name,
        } => {
            let res = match &as_compound_name {
                Some(name) => {
                    vidcut_interop::otio::import_as_compound_text(&text, name, base.as_deref())
                }
                None => vidcut_interop::otio::import_text(&text, base.as_deref()),
            };
            known.parsed_otio.push((text, base, as_compound_name, res));
        }
        Need::ParseOtioHoldsProject { text } => {
            let ok = vidcut_interop::otio::holds_project_text(&text);
            known.otio_holds_project.insert(text, ok);
        }
        Need::ParseCompoundStack {
            kept,
            video,
            base,
            fps,
        } => {
            let res = vidcut_interop::otio::stack_imported(&kept, video, base.as_deref(), fps);
            known.compound_stacks.push((kept, video, base, fps, res));
        }
        Need::CompoundKind { kept } => {
            let k = vidcut_project::model::Compound {
                id: vidcut_project::model::NextIds::first().alloc_timeline(),
                name: String::new(),
                bin: String::new(),
                removed: false,
                sequence_id: String::new(),
                frames: 0,
                sheet: vidcut_project::model::Sheet::new(
                    Rational::new(25, 1).unwrap(),
                    false,
                    0,
                    vidcut_project::model::Tracks::default(),
                ),
                kept_otio: Some(kept.clone()),
                kept: None,
                multicam: false,
                multicam_audio: vidcut_project::model::MulticamAudio::Source,
            };
            let s =
                vidcut_interop::otio::compound_kind(vidcut_project::model::Played::Compound(&k));
            known.compound_kinds.insert(kept, s);
        }
        Need::ParseEditorTitle { kept, height } => {
            let t = vidcut_interop::otio::titles::from_editor_text(kept.as_str(), height);
            known.editor_titles.push((kept, height, t));
        }
        Need::ParseSubtitles { bytes, path } => {
            let res = vidcut_interop::subtitles::parse(&bytes, &path);
            known.parsed_subtitles.push((bytes, path, res));
        }
        Need::FormatSubtitles {
            cues,
            format,
            writing,
        } => {
            let w = vidcut_interop::subtitles::write(
                &cues,
                format,
                &vidcut_interop::subtitles::Writing {
                    language: writing.language.as_deref(),
                    frame_rate: writing.frame_rate,
                    positions: writing.positions,
                    style: &writing.style,
                    timeline_height: writing.timeline_height,
                },
            );
            let out = vidcut_project::imported::SubtitleWritten {
                text: w.text,
                warnings: w.warnings,
            };
            known.formatted_subtitles.push((cues, format, writing, out));
        }
        Need::ReadStillSidecar { path, fps } => {
            let res = env.read_still_sidecar(&path, fps);
            known.sidecars.push((path, fps, res));
        }
        Need::MarkerThumbs {
            project,
            sheet_id,
            rows,
        } => {
            let thumbs = env.marker_thumbs(&project, &sheet_id, &rows);
            known.marker_thumbs.push((sheet_id, rows, thumbs));
        }
        Need::RenderStill {
            step,
            project,
            spec,
            dry_run,
        } => {
            let res = env.still(&project, &spec, true);
            known.rendered_stills.push((step, *spec, dry_run, res));
        }
        Need::ImportStillImage {
            step,
            image,
            lut,
            dest_dir,
        } => {
            let res = env.import_still_image(image.as_deref(), lut.as_deref(), &dest_dir, false);
            known
                .imported_stills
                .push((step, image, lut, dest_dir, res));
        }
        Need::Transcripts {
            step,
            media,
            stream,
        } => {
            let key = vidcut_edit::editor::present_key(&media);
            let res = env.transcripts(&media, stream);
            known.kept_transcripts.push((step, key, stream, res));
        }
        Need::KnownVoices => {
            known.known_voices = Some(env.known_voices());
        }
        Need::TimelineColors { project, sheet_id } => {
            let colors = env.timeline_colors(&project, &sheet_id);
            let media = project
                .media
                .iter()
                .map(|m| (m.id, m.color_space))
                .collect();
            known
                .timeline_colors
                .push((sheet_id, project.timeline_colors(), media, colors));
        }
        other if other.is_async() => {
            return Err(Error::internal("need is async"));
        }
        _ => unreachable!("all sync needs handled"),
    }
    Ok(())
}

pub(crate) fn has_otioz_import(request: &vidcut_commands::Request) -> bool {
    request.has_otioz_import()
}

pub(crate) fn unpacked_handed(u: Unpacked) -> Handed {
    vec![(
        (
            String::new(),
            Origin {
                name: Arc::from("otioz"),
                text: Arc::from(""),
            },
        ),
        Hand::Unpacked(u),
    )]
}

pub(crate) fn unpack_otioz_tracked(
    env: &AvEnv,
    request: &vidcut_commands::Request,
) -> Result<Unpacked> {
    let mut inner = UnpackedInner::default();
    let res = request
        .otioz_imports()
        .into_iter()
        .try_for_each(|(path, unpack)| {
            vidcut_interop::bundle::open_tracked(
                path,
                unpack,
                true,
                &env.caches.bundles,
                &mut inner.files,
                &mut inner.dirs,
            )
            .map(drop)
        });
    let unpacked = Unpacked(Arc::new(Mutex::new(inner)));
    res.map(|()| unpacked)
}

pub(crate) fn apply_powergrades(
    _env: &AvEnv,
    deltas: &[(vidcut_project::model::PowerGradesDelta, bool)],
) -> Result<()> {
    vidcut_storage::app_db::AppDb::apply_powergrades_deltas(deltas)
}

pub(crate) fn commit_effects(
    env: &AvEnv,
    pg: Option<&vidcut_project::model::PowerGradesDelta>,
    expected_pg: Option<&vidcut_project::model::PowerGrades>,
    file_effects: &vidcut_edit::editor::EditEffects,
    dry_run: bool,
) -> Result<()> {
    if let Some(delta) = pg {
        vidcut_storage::app_db::AppDb::apply_powergrades_if_matches(delta, expected_pg, dry_run)?;
    }
    if !dry_run && let Err(e) = apply_file_effects(env, file_effects) {
        if let Some(delta) = pg
            && let Err(re) =
                vidcut_storage::app_db::AppDb::apply_powergrades_deltas(&[(delta.clone(), false)])
        {
            vidcut_log::warn!("rolling back PowerGrades delta: {re}");
        }
        return Err(e);
    }
    Ok(())
}

pub(crate) fn take_file_effects(
    target: &mut vidcut_edit::editor::EditEffects,
) -> vidcut_edit::editor::EditEffects {
    let effects = std::mem::take(target);
    target.pg = effects.pg;
    vidcut_edit::editor::EditEffects {
        used_transcripts: Vec::new(),
        pg: None,
        file_writes: effects.file_writes,
        render_stills: effects.render_stills,
        import_stills: effects.import_stills,
        copy_stills: effects.copy_stills,
        export_stills: effects.export_stills,
        write_sidecars: effects.write_sidecars,
        remove_transcripts: effects.remove_transcripts,
        mask_puts: effects.mask_puts,
        remove_proxies: effects.remove_proxies,
        save_voices: effects.save_voices,
    }
}

pub(crate) fn apply_file_effects(
    env: &AvEnv,
    effects: &vidcut_edit::editor::EditEffects,
) -> Result<()> {
    let still_env = AvEnv {
        heard_only: false,
        ..env.clone()
    };
    for r in &effects.render_stills {
        still_env.still(&r.project, &r.spec, false)?;
    }
    for i in &effects.import_stills {
        env.import_still_image(i.image.as_deref(), i.lut.as_deref(), &i.dest_dir, true)?;
    }
    for c in &effects.copy_stills {
        env.copy_still(&c.from_dir, &c.to_dir, &c.name)?;
    }
    for e in &effects.export_stills {
        env.export_still_image(&e.src_exr, e.format, e.display_lut.as_deref(), &e.out)?;
    }
    for s in &effects.write_sidecars {
        env.write_still_sidecar(&s.path, &s.sidecar)?;
    }
    for w in &effects.file_writes {
        let res = match w {
            vidcut_edit::editor::FileWrite::Interop { path, bytes } => {
                vidcut_interop::write_file(path, bytes)
                    .map_err(|e| Error::new(vidcut_base::ErrorCode::Export, e.to_string()))
            }
            vidcut_edit::editor::FileWrite::BrawSidecar { path, settings } => {
                vidcut_media::decode::braw::write_braw_sidecar(path, settings)
            }
        };
        res?;
    }
    for r in &effects.remove_transcripts {
        env.remove_transcript(&r.media, r.stream, &r.key)?;
    }
    for (name, map) in &effects.mask_puts {
        env.caches.render.put_mask(name, map.clone());
    }
    for (dir, file) in &effects.remove_proxies {
        cache::remove_proxy(dir, file).map_err(|e| Error::media(e.to_string()))?;
    }
    for v in &effects.save_voices {
        env.save_known_voice(
            v.voice.as_deref(),
            v.name.as_deref(),
            v.color.clone(),
            v.sample.clone(),
            &v.model,
            false,
        )?;
    }
    Ok(())
}

pub(crate) fn known_values() -> vidcut_edit::editor::KnownValues {
    crate::cache_store::ready();
    vidcut_edit::editor::KnownValues {
        masks: vidcut_edit::editor::MaskLookup {
            has: Some(Arc::new(vidcut_render::has_stored_mask)),
            get: Some(Arc::new(vidcut_render::get_stored_mask)),
        },
        ..Default::default()
    }
}

pub(crate) fn apply_sync(
    editor: &mut vidcut_edit::Editor,
    envelope: vidcut_commands::Envelope,
    settings: &vidcut_edit::EditSettings,
    env: &AvEnv,
    playhead: Option<i64>,
) -> Result<vidcut_commands::Response> {
    if envelope.request.applies_directly() {
        return editor.apply(
            envelope,
            settings,
            playhead,
            vidcut_system::time::now_ms(),
            |deltas| apply_powergrades(env, deltas),
        );
    }
    let now_ms = vidcut_system::time::now_ms();
    let dry_run = envelope.dry_run;
    let mut known = known_values();
    loop {
        match editor.calculate(envelope.clone(), now_ms, settings, &known, playhead)? {
            vidcut_edit::editor::EditOutcome::Need(need) if !need.is_async() => {
                fetch_sync_need(need, env, &mut known)?;
            }
            vidcut_edit::editor::EditOutcome::Need(need) => {
                return Err(Error::usage(need.conflict_message()));
            }
            vidcut_edit::editor::EditOutcome::Done(mut out) => {
                let file_effects = take_file_effects(&mut out.effects);
                if !out.commits() {
                    if !dry_run {
                        apply_file_effects(env, &file_effects)?;
                    }
                    return Ok(out.response);
                }
                let expected_pg = known.powergrades.as_ref().and_then(|r| r.as_ref().ok());
                let res = editor.commit_with(*out, |pg| {
                    commit_effects(env, pg, expected_pg, &file_effects, dry_run)
                });
                if res.is_ok() && !dry_run {
                    env.commit_unpacked();
                }
                return res;
            }
        }
    }
}

pub(crate) fn preview_sync(
    p: &mut Project,
    commands: &[vidcut_commands::Request],
    settings: &vidcut_edit::EditSettings,
    env: &AvEnv,
) -> Result<()> {
    let now_ms = vidcut_system::time::now_ms();
    let mut known = known_values();
    loop {
        let mut trial = p.clone();
        match vidcut_edit::editor::preview_step(&mut trial, commands, settings, &known, now_ms)? {
            Ok(()) => {
                *p = trial;
                return Ok(());
            }
            Err(need) if !need.is_async() => {
                fetch_sync_need(need, env, &mut known)?;
            }
            Err(need) => return Err(Error::usage(need.conflict_message())),
        }
    }
}

pub(crate) fn outcome_sync(
    p: &Project,
    command: &vidcut_commands::Request,
    settings: &vidcut_edit::EditSettings,
    env: &AvEnv,
) -> Result<Project> {
    let now_ms = vidcut_system::time::now_ms();
    let mut known = known_values();
    loop {
        match vidcut_edit::editor::outcome_step(p, command, settings, &known, now_ms)? {
            Ok(out) => return Ok(out),
            Err(need) if !need.is_async() => {
                fetch_sync_need(need, env, &mut known)?;
            }
            Err(need) => return Err(Error::usage(need.conflict_message())),
        }
    }
}

pub(crate) fn project_from_otio_sync(
    path: &Path,
    format: &vidcut_project::model::Format,
    write: bool,
    env: &AvEnv,
    settings: &vidcut_edit::EditSettings,
) -> Result<(Project, Vec<String>)> {
    if write && vidcut_project::lookup::timelines::is_otioz(path) {
        env.open_timeline(path, None, true)?;
    }
    let mut known = known_values();
    loop {
        match vidcut_edit::editor::project_from_otio_step(path, format, write, settings, &known)? {
            Ok(out) => return Ok(out),
            Err(need) if !need.is_async() => {
                fetch_sync_need(need, env, &mut known)?;
            }
            Err(need) => return Err(Error::usage(need.conflict_message())),
        }
    }
}

pub(crate) fn verify_transcripts(used: &[vidcut_edit::editor::UsedTranscript]) -> Result<()> {
    for u in used {
        match u {
            vidcut_edit::editor::UsedTranscript::Mix {
                project,
                spec,
                asked,
                sound_key,
            } => {
                let plan = vidcut_plan::render::spec::build(project, spec)?;
                if heard_key(&plan, asked) != *sound_key {
                    return Err(Error::conflict(
                        "the timeline's sound changed while it was being transcribed; run it again",
                    ));
                }
            }
            vidcut_edit::editor::UsedTranscript::Files {
                project,
                files,
                asked,
                sound_key,
                ..
            } => {
                let plans: Vec<RenderPlan> = files
                    .iter()
                    .map(|(_, _, spec)| vidcut_plan::render::spec::build(project, spec))
                    .collect::<Result<_>>()?;
                if plans_sound_key(&plans, asked) != *sound_key {
                    return Err(Error::conflict(
                        "the files changed while they were being transcribed; run it again",
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn mask_size(size: vidcut_project::masks::Size) -> vidcut_analysis::mask::Size {
    match size {
        vidcut_project::masks::Size::Tiny => vidcut_analysis::mask::Size::Tiny,
        vidcut_project::masks::Size::Large => vidcut_analysis::mask::Size::Large,
    }
}

fn proxy_codec(codec: &str) -> Option<vidcut_settings::preferences::ProxyCodec> {
    vidcut_settings::preferences::ProxyCodec::from_id(codec)
        .filter(|c| *c != vidcut_settings::preferences::ProxyCodec::Auto)
}

pub(crate) fn proxy_encoders(
    codec: vidcut_settings::preferences::ProxyCodec,
    gpu: bool,
    decoding: bool,
) -> Vec<vidcut_export::proxy::ProxyEncoder> {
    let available = if gpu {
        crate::export::availability(false)
    } else {
        Default::default()
    };
    let plays = match codec {
        vidcut_settings::preferences::ProxyCodec::Auto => crate::export::plays(decoding),
        _ => None,
    };
    let plays: Vec<(&str, vidcut_media::hw::Kind)> = plays
        .iter()
        .flatten()
        .filter_map(|(codec, decoder)| {
            Some((codec.as_str(), vidcut_media::hw::Kind::with_label(decoder)?))
        })
        .collect();
    vidcut_export::proxy::encoders(codec, &available, &plays)
}

type CacheEncoders = Vec<(
    vidcut_export::proxy::ProxyEncoder,
    Option<vidcut_settings::preferences::CacheCodec>,
)>;

pub(crate) fn cache_encoders(
    codecs: &[(
        vidcut_settings::preferences::CacheCodec,
        Option<vidcut_settings::preferences::ProxyCodec>,
    )],
    gpu: bool,
    decoding: bool,
) -> Vec<CacheEncoders> {
    let available = if gpu {
        crate::export::availability(false)
    } else {
        Default::default()
    };
    let plays = crate::export::plays(decoding);
    let plays: Vec<(&str, vidcut_media::hw::Kind)> = plays
        .iter()
        .flatten()
        .filter_map(|(codec, decoder)| {
            Some((codec.as_str(), vidcut_media::hw::Kind::with_label(decoder)?))
        })
        .collect();
    codecs
        .iter()
        .map(|&c| vidcut_export::proxy::cache_encoders(c, &available, &plays))
        .collect()
}

pub(crate) fn av_error(e: vidcut_media::error::Error) -> Error {
    if vidcut_media::cancel::is_cancelled(&e) {
        Error::new(vidcut_base::ErrorCode::Cancelled, "cancelled")
    } else {
        crate::export::av_error(&e, vidcut_base::ErrorCode::Media, String::new())
    }
}

fn frame_rate(avg: (i32, i32), r: (i32, i32)) -> Option<Rational> {
    let rate = |(n, d): (i32, i32)| {
        (n > 0 && d > 0)
            .then(|| Rational::new(i64::from(n), i64::from(d)).ok())
            .flatten()
    };
    let (avg, r) = (rate(avg), rate(r));
    if let (Some(r), Some(avg)) = (r, avg)
        && let Some(standard) = Rational::snap_standard(r.as_f64())
        && (avg.as_f64() / standard.as_f64() - 1.0).abs() < 0.02
    {
        return Some(standard);
    }
    let avg = avg.or(r)?;
    Some(
        crate::env::snap_within(avg.as_f64(), 0.01)
            .or_else(|| Rational::snap_standard(avg.as_f64()))
            .unwrap_or(avg),
    )
}

fn snap_within(rate: f64, tolerance: f64) -> Option<Rational> {
    vidcut_project::time::STANDARD_RATES
        .iter()
        .filter_map(|&(n, d)| Rational::new(n, d).ok())
        .filter(|r| (rate / r.as_f64() - 1.0).abs() < tolerance)
        .min_by(|a, b| {
            (rate - a.as_f64())
                .abs()
                .total_cmp(&(rate - b.as_f64()).abs())
        })
}

fn convert(info: &vidcut_media::probe::MediaInfo) -> Result<MediaInfo> {
    let video = match &info.video {
        Some(v) => {
            let fps = frame_rate(v.avg_frame_rate, v.r_frame_rate).ok_or_else(|| {
                Error::media(format!("{}: unknown frame rate", info.path.display()))
            })?;
            let r = (v.r_frame_rate.0 > 0 && v.r_frame_rate.1 > 0)
                .then(|| f64::from(v.r_frame_rate.0) / f64::from(v.r_frame_rate.1));
            let avg = (v.avg_frame_rate.0 > 0 && v.avg_frame_rate.1 > 0)
                .then(|| f64::from(v.avg_frame_rate.0) / f64::from(v.avg_frame_rate.1));
            Some(VideoInfo {
                codec: v.codec.clone(),
                profile: v.profile.clone(),
                level: v.level,
                width: v.width,
                height: v.height,
                sar: [v.sar.0, v.sar.1],
                pix_fmt: v.pix_fmt.clone(),
                fps,
                vfr: matches!((r, avg), (Some(r), Some(avg)) if r > avg * 1.05),
                first_pts: v.first_frame_time.unwrap_or(0.0),
                duration: v.duration_secs.or(info.duration).unwrap_or(0.0).max(0.0),
                rotation: v.rotation,
                fields: v.top_field_first.map(|top| {
                    if top {
                        FieldOrder::Top
                    } else {
                        FieldOrder::Bottom
                    }
                }),
                hdr: match v.transfer.as_str() {
                    "smpte2084" => Some(Hdr::Pq),
                    "arib-std-b67" => Some(Hdr::Hlg),
                    _ => None,
                },
                still: v.still,
                mastering: v.hdr.mastering,
                light: v.hdr.light,
                hdr10plus: v.hdr.hdr10plus,
                alpha: v.alpha,
                dolby_vision: v.hdr.dolby_vision,
                raw: v.raw.clone(),
            })
        }
        None => None,
    };
    let audio = info
        .audio
        .iter()
        .enumerate()
        .map(|(i, a)| AudioInfo {
            index: i as u32,
            codec: a.codec.clone(),
            sample_rate: a.sample_rate,
            channels: a.channels,
            tracks: a.tracks,
            first_pts: a.first_secs.or(a.start_secs).unwrap_or(0.0),
            duration: (a.duration_secs.or(info.duration).unwrap_or(0.0)
                - (a.first_secs.unwrap_or(0.0) - a.start_secs.unwrap_or(0.0)))
            .max(0.0),
        })
        .collect::<Vec<_>>();
    let timecode = start_timecode(
        info.timecode.as_deref(),
        info.time_reference,
        video.as_ref(),
        &audio,
    );
    Ok(MediaInfo {
        format: info.format.clone(),
        duration: info.duration.unwrap_or(0.0),
        start_time: info.start_time.unwrap_or(0.0),
        video,
        audio,
        timecode,
    })
}

fn start_timecode(
    timecode: Option<&str>,
    time_reference: Option<u64>,
    video: Option<&VideoInfo>,
    audio: &[AudioInfo],
) -> Option<StartTimecode> {
    match video {
        Some(v) if v.still => None,
        Some(v) => {
            let tc = timecode?;
            let drop_frame = tc.contains([';', '.']) && v.fps.has_drop_frame();
            let count = vidcut_project::time::parse_media_timecode(tc, v.fps)
                .filter(|&c| c > 0 || drop_frame)?;
            Some(StartTimecode {
                count,
                rate: v.fps,
                drop_frame,
            })
        }
        None => {
            let rate = audio.first().map(|a| a.sample_rate)?;
            let count = i64::try_from(time_reference?).ok().filter(|&c| c > 0)?;
            Some(StartTimecode {
                count,
                rate: Rational::new(i64::from(rate), 1).ok()?,
                drop_frame: false,
            })
        }
    }
}

fn speech_options<'a>(
    asked: &Asked,
    gpu: bool,
    models: &'a Path,
) -> Result<vidcut_ai::transcribe::Options<'a>> {
    crate::cache_store::ready();
    let key = match asked.model.paid() && asked.model_file.is_none() {
        true => crate::services::key(asked.model)?,
        false => None,
    };
    Ok(vidcut_ai::transcribe::Options { models, gpu, key })
}

fn no_room(dir: &Path) -> Error {
    Error::media(format!(
        "{}: the disk cache has no room for this proxy: it stays under cache.limit and keeps \
         {}% of the disk free; free some space, or set playback_files.folder outside the cache dir",
        dir.display(),
        cache::KEEP_FREE_PERCENT
    ))
}

fn keep_transcript(
    memos: &Memos,
    media: &Media,
    stream: u32,
    speech: Arc<Speech>,
) -> Result<Arc<Speech>> {
    vidcut_project::transcript::spoken(&speech).map_err(Error::invalid)?;
    let origin = fingerprint::media_origin(media);
    let ext = transcript_ext(stream, &vidcut_edit::transcripts::key(&speech));
    let bytes = rmp_serde::to_vec_named(&*speech).map_err(|e| Error::internal(e.to_string()))?;
    cache::analysis::write(&origin, &ext, &origin.stamp(&bytes))
        .map_err(|e| Error::media(format!("{}.{ext}: {e}", origin.name)))?;
    memos
        .transcripts
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(origin, stream));
    Ok(speech)
}

#[cfg(test)]
mod tests {
    use super::{frame_rate, proxy_codec, start_timecode};
    use vidcut_project::model::{StartTimecode, VideoInfo};
    use vidcut_project::time::Rational;
    use vidcut_settings::preferences::ProxyCodec;

    #[test]
    fn a_proxy_names_its_codec_as_the_preference_does() {
        assert_eq!(proxy_codec("dnxhr"), Some(ProxyCodec::Dnxhr));
    }

    #[test]
    fn a_drop_frame_start_at_zero_says_how_it_counts() {
        let fps = Rational::new(30000, 1001).unwrap();
        let video = VideoInfo {
            codec: "h264".into(),
            profile: None,
            level: None,
            width: 1920,
            height: 1080,
            sar: [1, 1],
            pix_fmt: "yuv420p".into(),
            fps,
            vfr: false,
            first_pts: 0.0,
            duration: 10.0,
            rotation: 0,
            fields: None,
            hdr: None,
            still: false,
            mastering: None,
            light: None,
            hdr10plus: false,
            alpha: false,
            dolby_vision: None,
            raw: None,
        };
        let tc = start_timecode(Some("00:00:00;00"), None, Some(&video), &[]);
        let want = StartTimecode {
            count: 0,
            rate: fps,
            drop_frame: true,
        };
        assert_eq!(tc, Some(want));
    }

    #[test]
    fn frame_rates_from_stream_fields() {
        let f = |avg, r| frame_rate(avg, r).map(|r| r.to_string());
        assert_eq!(
            f((1000, 33), (30, 1)).as_deref(),
            Some("30"),
            "Matroska ms rounding"
        );
        assert_eq!(
            f((30000, 1001), (30000, 1001)).as_deref(),
            Some("30000/1001")
        );
        assert_eq!(f((5400, 181), (60, 1)).as_deref(), Some("30000/1001"));
        assert_eq!(
            f((24000, 1001), (24000, 1001)).as_deref(),
            Some("24000/1001")
        );
        assert_eq!(
            f((15, 1), (15, 1)).as_deref(),
            Some("15"),
            "non-standard rates stay exact"
        );
        assert_eq!(f((0, 0), (25, 1)).as_deref(), Some("25"));
    }
}
