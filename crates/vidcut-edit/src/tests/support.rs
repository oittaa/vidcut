use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn test_masks() -> &'static std::sync::Mutex<HashMap<String, Vec<u8>>> {
    struct TestMasks(std::sync::Mutex<HashMap<String, Vec<u8>>>);
    static TEST_MASKS: std::sync::LazyLock<TestMasks> =
        std::sync::LazyLock::new(|| TestMasks(Default::default()));
    &TEST_MASKS.0
}

fn test_mask_lookup() -> vidcut_edit::editor::MaskLookup {
    vidcut_edit::editor::MaskLookup {
        has: Some(Arc::new(|name| {
            test_masks().lock().is_ok_and(|m| m.contains_key(name))
        })),
        get: Some(Arc::new(|name| {
            let bytes = test_masks().lock().ok()?.get(name).cloned()?;
            vidcut_project::masks::from_bytes(&bytes)
        })),
    }
}
use vidcut_project::model::SheetId;

use serde::Deserialize;
use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{Changes, Envelope, Response};
use vidcut_edit::editor::GeneratedProxy;
use vidcut_edit::editor::{Editor, History, ProbedMedia};
use vidcut_plan::render::{AudioPiece, RenderPlan};
use vidcut_project::analysis::{AudioLevels, BusLoudness, Loudness, PictureStats};
use vidcut_project::folder::Folder;
use vidcut_project::model::{
    AudioInfo, ClipId, Head, ImageSequence, Media, MediaInfo, Project, Settings, TrackId, TrackMut,
    TrackSlot, TrackView, VideoInfo, proxy_size,
};
use vidcut_project::time::Rational;

pub(crate) fn media_info(secs: f64, fps: Rational, audio: bool) -> MediaInfo {
    MediaInfo {
        format: "mov,mp4,m4a,3gp,3g2,mj2".into(),
        duration: secs,
        start_time: 0.0,
        video: Some(VideoInfo {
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
            duration: secs,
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
        }),
        audio: if audio {
            vec![AudioInfo {
                index: 0,
                codec: "aac".into(),
                sample_rate: 48_000,
                channels: 2,
                tracks: Default::default(),
                first_pts: 0.0,
                duration: secs,
            }]
        } else {
            vec![]
        },
        timecode: None,
    }
}

pub(crate) fn still_info(width: u32, height: u32) -> MediaInfo {
    let mut info = media_info(0.04, Rational::new(25, 1).unwrap(), false);
    info.format = "png_pipe".into();
    let v = info.video.as_mut().expect("video");
    (v.codec, v.width, v.height, v.still) = ("png".into(), width, height, true);
    info
}

#[derive(Default)]
pub(crate) struct FakeEnv {
    pub files: HashMap<PathBuf, MediaInfo>,
    pub fonts: HashMap<PathBuf, vidcut_project::model::FontFile>,
    pub sequences: HashMap<PathBuf, (ImageSequence, u32, u32)>,
    pub levels: HashMap<PathBuf, AudioLevels>,
    pub pictures: HashMap<PathBuf, PictureStats>,
    pub subjects: HashMap<PathBuf, Arc<vidcut_project::analysis::Detections>>,
    pub proxy_rules: vidcut_settings::preferences::Proxies,
    pub sizes: HashMap<PathBuf, u64>,
    pub(crate) fingerprints: HashMap<PathBuf, String>,
    pub lost_proxies: HashSet<PathBuf>,
    pub others: Vec<PathBuf>,
    pub looks: Option<PathBuf>,
    pub transcripts: HashMap<PathBuf, Arc<vidcut_project::transcript::Speech>>,
    pub(crate) lens_distortions: HashMap<PathBuf, f64>,
    pub powergrades: std::sync::Mutex<vidcut_project::model::PowerGrades>,
    pub known_voices: std::sync::Mutex<vidcut_project::voices::Library>,
    pub tags: HashMap<PathBuf, vidcut_project::model::MediaTags>,
    pub index_layouts: HashMap<String, vidcut_settings::preferences::IndexColumnLayout>,
}

pub(crate) fn levels(secs: f64, loud: &[(f64, f64)]) -> AudioLevels {
    let peaks = (0..(secs * 100.0).round() as usize)
        .map(|i| {
            let t = i as f64 / 100.0;
            if loud.iter().any(|&(a, b)| t >= a && t < b) {
                0.5
            } else {
                0.001
            }
        })
        .collect();
    AudioLevels {
        per_second: 100,
        start: 0.0,
        peaks,
    }
}

pub(crate) fn pictures(secs: f64, fps: f64, shots: &[f64], black: &[(f64, f64)]) -> PictureStats {
    let n = (secs * fps).round() as usize;
    let pts: Vec<f64> = (0..n).map(|k| k as f64 / fps).collect();
    let score = pts
        .iter()
        .map(|&t| {
            if shots.iter().any(|&s| (t - s).abs() < 0.5 / fps) {
                60.0
            } else {
                0.5
            }
        })
        .collect();
    let black = pts
        .iter()
        .map(|&t| {
            if black.iter().any(|&(a, b)| t >= a && t < b) {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    PictureStats { pts, score, black }
}

pub(crate) fn read_looks(
    dir: &Path,
    kind: vidcut_settings::looks::LookKind,
) -> vidcut_settings::looks::Listing {
    let Ok(entries) = std::fs::read_dir(dir.join(kind.folder())) else {
        return vidcut_settings::looks::Listing::default();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let read = files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            (path, text)
        })
        .collect();
    vidcut_edit::ops::looks::listing_from(kind, read)
}

impl FakeEnv {
    pub(crate) fn settings(&self) -> vidcut_edit::editor::EditSettings {
        vidcut_edit::editor::EditSettings {
            proxy_rules: self.proxy_rules.clone(),
            subtitle_looks: self
                .looks
                .as_deref()
                .map(|dir| read_looks(dir, vidcut_settings::looks::LookKind::Subtitles))
                .unwrap_or_default(),
            title_looks: self
                .looks
                .as_deref()
                .map(|dir| read_looks(dir, vidcut_settings::looks::LookKind::Titles))
                .unwrap_or_default(),
            index_layouts: self
                .index_layouts
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            local_stamp: "2026-01-01-00:00:00".into(),
            proxy_dir: PathBuf::from("/proxies"),
            stills_dir: PathBuf::from("/stills"),
            powergrades_dir: PathBuf::from("/powergrades"),
            ..vidcut_edit::editor::EditSettings::default()
        }
    }

    pub(crate) fn looks(
        &self,
        kind: vidcut_settings::looks::LookKind,
    ) -> vidcut_settings::looks::Listing {
        self.looks
            .as_deref()
            .map(|dir| read_looks(dir, kind))
            .unwrap_or_default()
    }

    pub(crate) fn with(mut self, path: &str, info: MediaInfo) -> Self {
        self.files.insert(PathBuf::from(path), info);
        self
    }

    pub(crate) fn with_font(mut self, path: &str, font: vidcut_project::model::FontFile) -> Self {
        self.fonts.insert(PathBuf::from(path), font);
        self
    }
}

fn tree(dir: &Path, paths: &[PathBuf]) -> Folder {
    let mut files: Vec<PathBuf> = paths
        .iter()
        .filter(|p| p.parent() == Some(dir))
        .cloned()
        .collect();
    vidcut_project::folder::sort_by_name(&mut files);
    let mut dirs: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| {
            let mut parts = p.strip_prefix(dir).ok()?.components();
            let first = parts.next()?;
            parts.next()?;
            Some(dir.join(first))
        })
        .collect();
    dirs.sort();
    dirs.dedup();
    vidcut_project::folder::sort_by_name(&mut dirs);
    Folder {
        path: dir.to_path_buf(),
        files,
        folders: dirs.iter().map(|d| tree(d, paths)).collect(),
        error: None,
    }
}

impl FakeEnv {
    pub(crate) fn present(&self, m: &Media) -> bool {
        self.files.contains_key(&m.path) || self.sequences.contains_key(&m.path)
    }

    pub(crate) fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(format!("{}: {e}", path.display())),
            _ => Error::usage(format!("{}: {e}", path.display())),
        })
    }

    pub(crate) fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                Error::new(
                    vidcut_base::error::ErrorCode::Export,
                    format!("{}: {e}", parent.display()),
                )
            })?;
        }
        vidcut_system::temp::write(path, bytes).map_err(|e| {
            Error::new(
                vidcut_base::error::ErrorCode::Export,
                format!("{}: {e}", path.display()),
            )
        })
    }

    pub(crate) fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    pub(crate) fn open_timeline(
        &self,
        path: &Path,
        _unpack: Option<&Path>,
        _write: bool,
    ) -> Result<vidcut_project::imported::TimelineFile> {
        if vidcut_project::lookup::timelines::is_otioz(path) {
            return Err(Error::usage(format!(
                "{}: .otioz bundles are read by the vidcut program",
                path.display()
            )));
        }
        vidcut_interop::read_timeline_file(path)
    }

    pub(crate) fn export_still_image(
        &self,
        _src_exr: &Path,
        format: vidcut_project::model::StillFormat,
        display_lut: Option<&Path>,
        out: &Path,
    ) -> Result<()> {
        let tag = match display_lut {
            Some(l) => format!("still:{}:lut={}", format.ext(), l.display()),
            None => format!("still:{}", format.ext()),
        };
        self.write_file(out, tag.as_bytes())
    }

    pub(crate) fn import_still_image(
        &self,
        src_image: Option<&Path>,
        output_lut: Option<&Path>,
        _dest_dir: &Path,
    ) -> Result<String> {
        let mut seed = Vec::new();
        if let Some(p) = src_image {
            seed.extend_from_slice(&self.read_file(p)?);
        } else {
            seed.extend_from_slice(b"placeholder");
        }
        if let Some(l) = output_lut {
            seed.extend_from_slice(l.to_string_lossy().as_bytes());
        }
        Ok(format!(
            "{}.exr",
            vidcut_project::fingerprint::digest(&seed)
        ))
    }

    pub(crate) fn write_still_sidecar(
        &self,
        path: &Path,
        sidecar: &vidcut_project::model::StillSidecar,
    ) -> Result<()> {
        vidcut_interop::still::write(path, sidecar)
    }

    pub(crate) fn read_still_sidecar(
        &self,
        path: &Path,
        fps: vidcut_project::time::Rational,
    ) -> Result<vidcut_project::model::StillSidecar> {
        vidcut_interop::still::read(path, fps)
    }

    pub(crate) fn probe(&self, path: &Path) -> Result<ProbedMedia> {
        if let Some(font) = self.fonts.get(path).cloned() {
            return Ok(ProbedMedia {
                path: path.to_path_buf(),
                size: self.sizes.get(path).copied().unwrap_or(1024),
                mtime_ns: 0,
                info: MediaInfo {
                    format: "ttf".into(),
                    duration: 0.0,
                    start_time: 0.0,
                    video: None,
                    audio: Vec::new(),
                    timecode: None,
                },
                sequence: None,
                fingerprint: self.fingerprints.get(path).cloned(),
                subtitles: None,
                font: Some(font),
                tags: self.tags.get(path).cloned().unwrap_or_default(),
            });
        }
        let info = self
            .files
            .get(path)
            .cloned()
            .ok_or_else(|| Error::media(format!("cannot open {}", path.display())))?;
        Ok(ProbedMedia {
            path: path.to_path_buf(),
            size: self.sizes.get(path).copied().unwrap_or(1),
            mtime_ns: 0,
            info,
            sequence: None,
            fingerprint: self.fingerprints.get(path).cloned(),
            subtitles: None,
            font: None,
            tags: self.tags.get(path).cloned().unwrap_or_default(),
        })
    }

    pub(crate) fn probe_sequence(&self, path: &Path, rate: Rational) -> Result<ProbedMedia> {
        let dir = path.parent().unwrap_or(Path::new(""));
        let (first, (s, w, h)) = self
            .sequences
            .iter()
            .find(|(_, (s, ..))| (0..s.count).any(|k| s.file(dir, k) == path))
            .ok_or_else(|| Error::media(format!("{}: not a numbered image", path.display())))?;
        let secs = rate.frames_to_secs(s.count as i64);
        let mut info = media_info(secs, rate, false);
        info.format = "image2".into();
        let v = info.video.as_mut().expect("video");
        (v.codec, v.width, v.height) = ("png".into(), *w, *h);
        Ok(ProbedMedia {
            path: first.clone(),
            size: self.sizes.get(first).copied().unwrap_or(1),
            mtime_ns: 0,
            info,
            sequence: Some(s.clone()),
            fingerprint: self.fingerprints.get(first).cloned(),
            subtitles: None,
            font: None,
            tags: self.tags.get(path).cloned().unwrap_or_default(),
        })
    }

    pub(crate) fn still(
        &self,
        _p: &Project,
        _spec: &vidcut_project::measure::PlanSpec,
        _dry_run: bool,
    ) -> Result<String> {
        Ok("still.exr".into())
    }

    pub(crate) fn copy_still(&self, _from_dir: &Path, _to_dir: &Path, _name: &str) -> Result<()> {
        Ok(())
    }

    pub(crate) fn find_files(
        &self,
        dirs: &[PathBuf],
        names: &std::collections::HashSet<std::ffi::OsString>,
    ) -> HashMap<std::ffi::OsString, Vec<PathBuf>> {
        let mut found: HashMap<std::ffi::OsString, Vec<PathBuf>> = HashMap::new();
        let mut paths: Vec<&PathBuf> = self.files.keys().chain(self.sequences.keys()).collect();
        paths.sort();
        for p in paths {
            if let Some(name) = p.file_name().filter(|n| names.contains(*n))
                && dirs.iter().any(|d| p.starts_with(d))
            {
                found
                    .entry(name.to_os_string())
                    .or_default()
                    .push(p.clone());
            }
        }
        found
    }

    pub(crate) fn read_folder(&self, dir: &Path) -> Result<Folder> {
        let frames = self.sequences.iter().flat_map(|(first, (s, ..))| {
            let at = first.parent().unwrap_or(Path::new("")).to_path_buf();
            (0..s.count).map(move |k| s.file(&at, k))
        });
        let mut paths: Vec<PathBuf> = self
            .files
            .keys()
            .cloned()
            .chain(frames)
            .chain(self.others.iter().cloned())
            .filter(|p| p.starts_with(dir) && p != dir)
            .collect();
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return Err(Error::media(format!("{}: no such folder", dir.display())));
        }
        Ok(tree(dir, &paths))
    }

    pub(crate) fn fulfill(
        &self,
        need: vidcut_edit::editor::Need,
        known: &mut vidcut_edit::editor::KnownValues,
    ) -> Result<()> {
        use vidcut_edit::editor::Need;
        match need {
            Need::Probe { path, rate } => {
                let res = match rate {
                    Some(r) => self.probe_sequence(&path, r),
                    None => self.probe(&path),
                };
                known.probes.insert((path, rate), res);
            }
            Need::ProbeMany { items } => {
                for (path, rate) in items {
                    let res = match rate {
                        Some(r) => self.probe_sequence(&path, r),
                        None => self.probe(&path),
                    };
                    known.probes.insert((path, rate), res);
                }
            }
            Need::FindFiles { dirs, names } => {
                let set = names.iter().cloned().collect();
                let found = self.find_files(&dirs, &set);
                known.found_files.push((dirs, names, found));
            }
            Need::ReadFolder { path } => {
                let res = self.read_folder(&path);
                known.folders.insert(path, res);
            }
            Need::MediaDetails { media } => {
                let key = vidcut_edit::editor::present_key(&media);
                known.media_details.insert(
                    key,
                    Err(Error::usage("files are read by the vidcut program")),
                );
            }
            Need::ReadFile { path } => {
                let res = self.read_file(&path);
                known.files.insert(path, res);
            }
            Need::ReadBrawSidecar { path, .. } => {
                let res = self.read_file(&path).and_then(|bytes| {
                    serde_json::from_slice(&bytes)
                        .map_err(|e| Error::media(format!("sidecar JSON is not valid: {e}")))
                });
                known.braw_sidecars.insert(path, res);
            }
            Need::Exists { path } => {
                let ok = self.exists(&path);
                known.exists.insert(path, ok);
            }
            Need::Present { media } => {
                for m in media {
                    let ok = self.present(&m);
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
                let res = self.open_timeline(&path, unpack.as_deref(), false);
                known.timelines.push((step, path, unpack, write, res));
            }
            Need::ParseOtio {
                text,
                base,
                as_compound_name,
            } => {
                let res = serde_json::from_str::<Value>(&text)
                    .map_err(|e| Error::usage(format!("not an OTIO (JSON) file: {e}")))
                    .and_then(|doc| {
                        let doc = match &as_compound_name {
                            Some(name) => vidcut_interop::otio::as_compound(&doc, name)?,
                            None => doc,
                        };
                        vidcut_interop::otio::import(&doc, base.as_deref())
                    });
                known.parsed_otio.push((text, base, as_compound_name, res));
            }
            Need::ParseOtioHoldsProject { text } => {
                let ok = serde_json::from_str::<Value>(&text)
                    .ok()
                    .is_some_and(|doc| vidcut_interop::otio::holds_project(&doc));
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
                    id: serde_json::from_value(serde_json::json!("t1")).unwrap(),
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
                let s = vidcut_interop::otio::compound_kind(
                    vidcut_project::model::Played::Compound(&k),
                );
                known.compound_kinds.insert(kept, s);
            }
            Need::ParseEditorTitle { kept, height } => {
                let t = serde_json::from_str::<Value>(kept.as_str())
                    .ok()
                    .and_then(|v| vidcut_interop::otio::titles::from_editor(&v, height));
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
                let res = self.read_still_sidecar(&path, fps);
                known.sidecars.push((path, fps, res));
            }
            Need::MarkerThumbs { sheet_id, rows, .. } => {
                known.marker_thumbs.push((sheet_id, rows, Vec::new()));
            }
            Need::RenderStill {
                step,
                project,
                spec,
                dry_run,
            } => {
                let res = self.still(&project, &spec, dry_run);
                known.rendered_stills.push((step, *spec, dry_run, res));
            }
            Need::ImportStillImage {
                step,
                image,
                lut,
                dest_dir,
            } => {
                let res = self.import_still_image(image.as_deref(), lut.as_deref(), &dest_dir);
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
                let res = self.transcripts(&media, stream);
                known.kept_transcripts.push((step, key, stream, res));
            }
            Need::KnownVoices => {
                known.known_voices = Some(self.known_voices());
            }
            Need::SaveKnownVoice {
                step,
                voice,
                name,
                color,
                sample,
                model,
                dry_run,
            } => {
                let res = self.known_voices().and_then(|mut lib| {
                    let (saved, created) = lib.enroll(
                        voice.as_deref(),
                        name.as_deref(),
                        color.clone(),
                        sample.clone(),
                        &model,
                    )?;
                    known.known_voices = Some(Ok(lib));
                    Ok((saved, created, PathBuf::from("voices.json")))
                });
                known
                    .saved_voices
                    .push((step, voice, name, color, sample, model, dry_run, res));
            }
            Need::VoiceSpanSignature {
                step,
                project: _,
                media,
                stream,
                spec,
                span,
                download,
            } => {
                let res = Err(Error::usage(
                    "voice signatures are measured by the vidcut program",
                ));
                known
                    .voice_span_signatures
                    .push((step, media.id, stream, *spec, span, download, res));
            }
            Need::Loudness {
                step,
                project,
                spec,
                history,
            } => {
                let res = self.loudness(&project, &spec);
                known.loudness.push((step, *spec, history, res));
            }
            Need::DuckingGraph {
                step,
                project,
                sheet_id,
                target,
                duck,
                range,
            } => {
                let res = self.ducking_graph(&project, &sheet_id, target, &duck, range);
                known
                    .ducking_graphs
                    .push((step, sheet_id, target, duck, range, res));
            }
            Need::MeasureDucking {
                step,
                project,
                sheet_id,
                target,
                duck,
                download,
            } => {
                let res = self.measure_ducking(&project, &sheet_id, target, &duck, download);
                known
                    .measured_ducking
                    .push((step, sheet_id, target, duck, download, res));
            }
            Need::SilentParts {
                step,
                project,
                sheet_id,
                target,
                settings,
                speech,
                download,
            } => {
                let res = self.silent_parts(
                    &project,
                    &sheet_id,
                    target,
                    &settings,
                    speech.as_ref(),
                    download,
                );
                known
                    .silent_parts
                    .push((step, sheet_id, target, settings, speech, download, res));
            }
            Need::QuietEdges {
                step,
                project,
                sheet_id,
                spans,
                reach_secs,
            } => {
                let res = self.quiet_edges(&project, &sheet_id, &spans, reach_secs);
                known
                    .quiet_edges
                    .push((step, sheet_id, spans, reach_secs, res));
            }
            Need::SoundMatch { a, b, listen } => {
                let key_a = vidcut_edit::editor::present_key(&a);
                let key_b = vidcut_edit::editor::present_key(&b);
                let res = self.sound_match(&a, &b, listen);
                known.sound_matches.push((key_a, key_b, listen, res));
            }
            Need::SmartSwitchEnvelope {
                media,
                stream,
                better,
            } => {
                let key = vidcut_edit::editor::present_key(&media);
                let res = self.smart_switch_envelope(&media, stream, better);
                known
                    .smart_switch_envelopes
                    .push((key, stream, better, res));
            }
            Need::PictureStats { media } => {
                let key = vidcut_edit::editor::present_key(&media);
                let res = self.picture_stats(&media);
                known.picture_stats.push((key, res));
            }
            Need::TimelineColors { project, sheet_id } => {
                let colors = self.timeline_colors(&project, &sheet_id);
                let media = project
                    .media
                    .iter()
                    .map(|m| (m.id, m.color_space))
                    .collect();
                known
                    .timeline_colors
                    .push((sheet_id, project.timeline_colors(), media, colors));
            }
            Need::AutoBalance {
                step,
                project: _,
                spec,
                legacy,
            } => {
                let res = Err(Error::usage(
                    "Auto Color reads the picture in the vidcut program",
                ));
                known.auto_balances.push((step, *spec, legacy, res));
            }
            Need::PickedColors {
                step,
                project: _,
                spec,
                places,
            } => {
                let res = Err(Error::usage(
                    "the picker reads the picture in the vidcut program",
                ));
                known.picked_colors.push((step, *spec, places, res));
            }
            Need::VoiceIsolation { download } => {
                let res = Err(Error::usage("voice isolation runs in the vidcut program"));
                known.voice_isolation.push((download, res));
            }
            Need::AiUpscaler { upscaler, download } => {
                let res = Err(Error::usage("the AI upscalers run in the vidcut program"));
                known.ai_upscalers.push((upscaler, download, res));
            }
            Need::Interpolator { retime, download } => {
                let res = Err(Error::usage(
                    "the frame interpolation models run in the vidcut program",
                ));
                known.interpolators.push((retime, download, res));
            }
            Need::Subjects {
                media,
                subject,
                look,
                download,
            } => {
                let key = vidcut_edit::editor::present_key(&media);
                let res = self.subjects(&media, subject, look, download);
                known.subjects.push((key, subject, look, download, res));
            }
            Need::Salience {
                media,
                look,
                download,
            } => {
                let key = vidcut_edit::editor::present_key(&media);
                let res = Err(Error::usage(
                    "what stands out in a picture is found by the vidcut program",
                ));
                known.salience.push((key, look, download, res));
            }
            Need::Tracked {
                step,
                media,
                spec,
                follow,
                download,
                ..
            } => {
                let key = vidcut_edit::editor::present_key(&media);
                let res = Err(Error::usage(
                    "a thing in a picture is followed by the vidcut program",
                ));
                known
                    .tracked
                    .push((step, key, *spec, follow, download, res));
            }
            Need::Shake {
                step,
                media,
                spec,
                look,
                ..
            } => {
                let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
                let res = Err(Error::usage(
                    "the motion of the camera is measured by the vidcut program",
                ));
                known.shakes.push((step, keys, *spec, look, res));
            }
            Need::LensDistortion {
                step,
                project,
                media,
                spec,
                frame,
            } => {
                let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
                let res = self.lens_distortion(&project, &media, &spec, frame);
                known.lens_distortions.push((step, keys, *spec, frame, res));
            }
            Need::WindowFlow {
                step,
                media,
                spec,
                look,
                ..
            } => {
                let keys = media.iter().map(vidcut_edit::editor::present_key).collect();
                let res = Err(Error::usage("a window is tracked by the vidcut program"));
                known.window_flows.push((step, keys, *spec, look, res));
            }
            Need::SubjectMasks {
                step,
                spec,
                size,
                subjects,
                download,
                ..
            } => {
                let res = Err(Error::usage(
                    "the Magic Mask reads the picture in the vidcut program",
                ));
                known
                    .subject_masks
                    .push((step, *spec, size, subjects, download, res));
            }
            Need::SubjectTracks { step, need, .. } => {
                let res = Err(Error::usage(
                    "the Magic Mask reads the picture in the vidcut program",
                ));
                known.subject_tracks.push((step, *need, res));
            }
            Need::ProxyFile { dir, file } => {
                let path = dir.join(&file);
                let ok = self.proxy_present(&path);
                known.proxy_files.insert((dir, file), (path, ok));
            }
            Need::IsDir { path } => {
                known.is_dir.insert(path.clone(), path.is_dir());
            }
            Need::PowerGrades => {
                known.powergrades = Some(self.load_powergrades());
            }
            Need::GenerateProxy {
                step,
                media,
                longest,
                codec,
                dir,
                dry_run,
            } => {
                let res = self.generate_proxy(&media, longest, codec.as_deref(), &dir, dry_run);
                known.generated_proxies.push((
                    (
                        step,
                        media.id,
                        vidcut_edit::editor::present_key(&media),
                        media.color_space,
                    ),
                    (longest, codec, dir, dry_run),
                    res,
                ));
            }
            Need::Voiceover(_) => return Err(Error::usage("the vidcut program records")),
            Need::Transcribe { .. }
            | Need::TranscribeFiles { .. }
            | Need::HeardSpeech { .. }
            | Need::VoiceSignatures { .. } => {
                return Err(Error::usage("speech is transcribed by the vidcut program"));
            }
        }
        Ok(())
    }

    pub(crate) fn apply_powergrades(
        &self,
        deltas: &[(vidcut_project::model::PowerGradesDelta, bool)],
    ) -> Result<()> {
        let mut pg = self.load_powergrades()?;
        for (delta, forward) in deltas {
            delta.apply(&mut pg, *forward);
        }
        self.save_powergrades(&pg)
    }

    pub(crate) fn apply_file_effects(
        &self,
        effects: &vidcut_edit::editor::EditEffects,
    ) -> Result<()> {
        for r in &effects.render_stills {
            self.still(&r.project, &r.spec, false)?;
        }
        for i in &effects.import_stills {
            self.import_still_image(i.image.as_deref(), i.lut.as_deref(), &i.dest_dir)?;
        }
        for c in &effects.copy_stills {
            self.copy_still(&c.from_dir, &c.to_dir, &c.name)?;
        }
        for e in &effects.export_stills {
            self.export_still_image(&e.src_exr, e.format, e.display_lut.as_deref(), &e.out)?;
        }
        for s in &effects.write_sidecars {
            self.write_still_sidecar(&s.path, &s.sidecar)?;
        }
        for w in &effects.file_writes {
            match w {
                vidcut_edit::editor::FileWrite::Interop { path, bytes } => {
                    self.write_file(path, bytes)?;
                }
                vidcut_edit::editor::FileWrite::BrawSidecar { path, settings } => {
                    let bytes = serde_json::to_vec_pretty(settings)
                        .map_err(|e| Error::media(e.to_string()))?;
                    self.write_file(path, &bytes)?;
                }
            }
        }
        for (name, map) in &effects.mask_puts {
            if let Some(bytes) = vidcut_project::masks::to_bytes(map)
                && let Ok(mut m) = test_masks().lock()
            {
                m.insert(name.to_string(), bytes);
            }
        }
        for v in &effects.save_voices {
            self.save_known_voice(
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

    pub(crate) fn apply_with_env(
        &self,
        ed: &mut Editor,
        envelope: Envelope,
        playhead: Option<i64>,
    ) -> Result<Response> {
        use vidcut_commands::{ProjectCommand, Request};
        if matches!(
            &envelope.request,
            Request::Project(
                ProjectCommand::HistoryUndo(_)
                    | ProjectCommand::HistoryRedo(_)
                    | ProjectCommand::HistoryGo { .. }
                    | ProjectCommand::HistoryMark { .. }
                    | ProjectCommand::HistoryUnmark { .. }
                    | ProjectCommand::HistoryRestore { .. }
                    | ProjectCommand::HistoryGet { .. }
            ) | Request::Export(vidcut_commands::ExportCommand::RenderEnded { .. })
        ) {
            return ed.apply(envelope, &self.settings(), playhead, 0, |deltas| {
                self.apply_powergrades(deltas)
            });
        }
        let settings = self.settings();
        let mut known = vidcut_edit::editor::KnownValues {
            masks: test_mask_lookup(),
            ..Default::default()
        };
        loop {
            match ed.calculate(envelope.clone(), 0, &settings, &known, playhead)? {
                vidcut_edit::editor::EditOutcome::Need(need) => self.fulfill(need, &mut known)?,
                vidcut_edit::editor::EditOutcome::Done(mut out) => {
                    let dry_run = out.dry_run;
                    let effects = std::mem::take(&mut out.effects);
                    out.effects.pg = effects.pg;
                    let file_effects = vidcut_edit::editor::EditEffects {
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
                    };
                    if !out.commits() {
                        if !dry_run {
                            self.apply_file_effects(&file_effects)?;
                        }
                        return Ok(out.response);
                    }
                    return ed.commit_with(*out, |pg| {
                        if let Some(delta) = pg {
                            self.apply_powergrades(&[(delta.clone(), true)])?;
                        }
                        if !dry_run {
                            self.apply_file_effects(&file_effects)
                        } else {
                            Ok(())
                        }
                    });
                }
            }
        }
    }

    pub(crate) fn open_otio_env(
        &self,
        doc: &Value,
        base: Option<&Path>,
    ) -> Result<Option<(Project, Vec<String>)>> {
        let text = serde_json::to_string(doc).map_err(|e| Error::usage(e.to_string()))?;
        let settings = self.settings();
        let mut known = vidcut_edit::editor::KnownValues {
            masks: test_mask_lookup(),
            ..Default::default()
        };
        let mut used = Vec::new();
        let mut file_writes = Vec::new();
        let mut render_stills = Vec::new();
        let mut import_stills = Vec::new();
        let mut copy_stills = Vec::new();
        let mut export_stills = Vec::new();
        let mut write_sidecars = Vec::new();
        let mut remove_transcripts = Vec::new();
        let mut mask_puts = Vec::new();
        let mut remove_proxies = Vec::new();
        let mut save_voices = Vec::new();
        loop {
            let calc = vidcut_edit::editor::CalcCtx {
                settings: &settings,
                known: &known,
                used: &mut used,
                file_writes: &mut file_writes,
                render_stills: &mut render_stills,
                import_stills: &mut import_stills,
                copy_stills: &mut copy_stills,
                export_stills: &mut export_stills,
                write_sidecars: &mut write_sidecars,
                remove_transcripts: &mut remove_transcripts,
                mask_puts: &mut mask_puts,
                remove_proxies: &mut remove_proxies,
                save_voices: &mut save_voices,
                now_ms: 0,
                step: 0,
            };
            match vidcut_edit::editor::open_otio_calc(&text, base, &calc) {
                Ok(v) => return Ok(v),
                Err(vidcut_edit::editor::Missing::Err(e)) => return Err(e),
                Err(vidcut_edit::editor::Missing::Need(need)) => self.fulfill(*need, &mut known)?,
            }
        }
    }

    fn with_audio_sources<T>(
        &self,
        f: impl FnOnce(&vidcut_plan::render::ducking::AudioSources<'_>) -> T,
    ) -> T {
        let audio_levels = |m: &Media, s: u32| self.audio_levels(m, s);
        let fine_audio_levels = |m: &Media, s: u32| self.audio_levels(m, s);
        let voice_activity = |_: &Media, _: u32, _: bool| {
            Err(Error::usage("speech is detected by the vidcut program"))
        };
        let sources = vidcut_plan::render::ducking::AudioSources {
            audio_levels: &audio_levels,
            fine_audio_levels: &fine_audio_levels,
            voice_activity: &voice_activity,
        };
        f(&sources)
    }

    fn audio_levels(&self, media: &Media, _stream: u32) -> Result<Arc<AudioLevels>> {
        Ok(Arc::new(
            self.levels
                .get(&media.path)
                .cloned()
                .unwrap_or_else(|| levels(media.info.duration, &[(0.0, media.info.duration)])),
        ))
    }

    fn smart_switch_envelope(
        &self,
        media: &Media,
        stream: u32,
        _better: bool,
    ) -> Result<Arc<vidcut_project::analysis::SoundEnvelope>> {
        let levels = self.audio_levels(media, stream)?;
        Ok(Arc::new(vidcut_project::analysis::SoundEnvelope {
            per_second: levels.per_second,
            start: levels.start,
            rms: levels.peaks.clone(),
        }))
    }

    pub(crate) fn sound_match(
        &self,
        _a: &Media,
        _b: &Media,
        _listen: vidcut_project::analysis::Listen,
    ) -> Result<Option<vidcut_project::analysis::SoundMatch>> {
        Ok(None)
    }

    fn subjects(
        &self,
        media: &Media,
        _subject: vidcut_project::model::Subject,
        _look: vidcut_project::analysis::Look,
        _download: bool,
    ) -> Result<Arc<vidcut_project::analysis::Detections>> {
        Ok(self.subjects.get(&media.path).cloned().unwrap_or_default())
    }

    fn transcripts(
        &self,
        media: &Media,
        _stream: u32,
    ) -> Result<Vec<vidcut_edit::transcripts::Kept>> {
        Ok(self
            .transcripts
            .get(&media.path)
            .map(|s| vidcut_edit::transcripts::Kept {
                key: vidcut_edit::transcripts::key(s),
                made: 0,
                speech: s.clone(),
            })
            .into_iter()
            .collect())
    }

    fn known_voices(&self) -> Result<vidcut_project::voices::Library> {
        Ok(self
            .known_voices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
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
        let mut guard = self.known_voices.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.clone();
        let (saved, created) = next.enroll(voice, name, color, sample, model)?;
        if !dry_run {
            *guard = next;
        }
        Ok((saved, created, PathBuf::from("voices.json")))
    }

    fn picture_stats(&self, media: &Media) -> Result<Arc<PictureStats>> {
        let fps = media.info.video.as_ref().map_or(25.0, |v| v.fps.as_f64());
        Ok(Arc::new(
            self.pictures
                .get(&media.path)
                .cloned()
                .unwrap_or_else(|| pictures(media.info.duration, fps, &[], &[])),
        ))
    }

    fn timeline_colors(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> vidcut_project::model::TimelineSpace {
        vidcut_plan::render::timeline_colors(p, sheet_id)
    }

    fn lens_distortion(
        &self,
        _p: &Project,
        media: &[Media],
        _spec: &vidcut_project::measure::PlanSpec,
        _frame: i64,
    ) -> Result<f64> {
        Ok(media
            .first()
            .and_then(|m| self.lens_distortions.get(&m.path).copied())
            .unwrap_or(0.0))
    }

    fn ducking_graph(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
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

    fn measure_ducking(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: TrackId,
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

    #[allow(dead_code)]
    fn heard_speech(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        heard: &[TrackId],
        download: bool,
    ) -> Result<Vec<(f64, f64)>> {
        self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::heard_speech_with(p, sheet_id, heard, sources, download)
        })
    }

    fn silent_parts(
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

    fn quiet_edges(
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

    fn loudness(
        &self,
        p: &Project,
        spec: &vidcut_project::measure::PlanSpec,
    ) -> Result<Vec<BusLoudness>> {
        let plan = self.with_audio_sources(|sources| {
            vidcut_plan::render::spec::build_heard(p, spec, sources)
        })?;
        let gains: Vec<f64> = plan
            .audio
            .iter()
            .flatten()
            .filter_map(|p| match p {
                AudioPiece::Source { gain_db, .. } => Some(*gain_db),
                AudioPiece::Silence { .. } => None,
            })
            .collect();
        let integrated = match gains.iter().cloned().reduce(f64::max) {
            Some(g) => -20.0 + g,
            None => f64::NEG_INFINITY,
        };
        let loudness = Loudness {
            integrated,
            range: 0.0,
            true_peak: integrated + 6.0,
            sample_peak: integrated + 5.0,
            momentary_max: integrated + 2.0,
            short_max: integrated + 1.0,
        };
        let bus = plan.buses.get(plan.bus).map(|b| b.id);
        Ok(vec![BusLoudness {
            bus,
            loudness,
            history: None,
        }])
    }
}

impl FakeEnv {
    pub(crate) fn load_powergrades(&self) -> Result<vidcut_project::model::PowerGrades> {
        Ok(self
            .powergrades
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    pub(crate) fn save_powergrades(&self, pg: &vidcut_project::model::PowerGrades) -> Result<()> {
        *self.powergrades.lock().unwrap_or_else(|e| e.into_inner()) = pg.clone();
        Ok(())
    }

    pub(crate) fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        _dry_run: bool,
    ) -> Result<GeneratedProxy> {
        let v = media
            .info
            .video
            .as_ref()
            .ok_or_else(|| Error::invalid(format!("{} has no picture", media.id)))?;
        let (w, h) = v.display_size();
        let (w, h) = proxy_size(w, h, longest);
        Ok(GeneratedProxy {
            path: dir.join(format!("{}-{}x{h}.mkv", media.id, w)),
            width: w,
            height: h,
            codec: codec.unwrap_or("h264").into(),
            made_with: None,
            copies: None,
        })
    }

    pub(crate) fn proxy_present(&self, path: &Path) -> bool {
        !self.lost_proxies.contains(path)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TestResponse {
    pub rev: u64,
    pub changes: Changes,
    pub result: Value,
    pub dry_run: bool,
    pub via: String,
    pub warnings: Vec<String>,
}

impl From<Response> for TestResponse {
    fn from(r: Response) -> Self {
        let result = vidcut_json::response_result_public_json(&r);
        Self {
            rev: r.rev,
            changes: r.changes,
            result,
            dry_run: r.dry_run,
            via: r.via,
            warnings: r.warnings,
        }
    }
}

pub(crate) struct Fixture {
    pub editor: Editor,
    pub env: FakeEnv,
}

impl Fixture {
    pub(crate) fn sheet(&self) -> SheetId {
        self.editor.project().open_sheet()
    }

    pub(crate) fn new(media: &[(f64, bool)]) -> Self {
        let fps = Rational::new(25, 1).unwrap();
        let mut env = FakeEnv::default();
        let mut paths = Vec::new();
        for (i, (secs, audio)) in media.iter().enumerate() {
            let path = format!("/media/{}.mp4", i + 1);
            env = env.with(&path, media_info(*secs, fps, *audio));
            paths.push(path);
        }
        let settings = Settings {
            fps,
            auto_format: false,
            ..Settings::default()
        };
        let mut project = Project::new(settings);
        let mut timeline = project.new_timeline("Timeline 1".into(), String::new());
        timeline.sheet.start_tc = 0;
        project.add_timeline(timeline);
        let mut f = Self {
            editor: Editor::new(project, History::default()),
            env,
        };
        if !paths.is_empty() {
            f.ok(json!({"method": "media.add", "params": {"paths": paths}}));
        }
        f
    }

    fn try_req(&mut self, req: Value) -> Result<TestResponse> {
        let env = vidcut_json::envelope_from_json(req)?;
        self.env
            .apply_with_env(&mut self.editor, env, None)
            .map(TestResponse::from)
    }

    pub(crate) fn ok(&mut self, req: Value) -> TestResponse {
        let desc = req.to_string();
        self.try_req(req).unwrap_or_else(|e| panic!("{desc}: {e}"))
    }

    pub(crate) fn err(&mut self, req: Value) -> Error {
        let desc = req.to_string();
        let before = self.editor.project().clone();
        let e = self
            .try_req(req)
            .err()
            .unwrap_or_else(|| panic!("{desc} should fail"));
        assert_eq!(
            self.editor.project(),
            &before,
            "a failed request must not change the project"
        );
        e
    }

    pub(crate) fn v1(&self) -> Vec<(ClipId, i64, i64, i64)> {
        self.editor
            .project()
            .tracks(&self.sheet())
            .by_slot(TrackSlot::MAIN)
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.id, c.start, c.duration, c.source_in))
            .collect()
    }

    pub(crate) fn track(&self, id: &str) -> Vec<(ClipId, i64, i64, i64)> {
        track(self.editor.project(), &self.sheet(), id)
            .map(|t| {
                t.clips
                    .iter()
                    .map(|c| (c.id, c.start, c.duration, c.source_in))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn sound(&self, id: ClipId) -> Option<(i64, i64)> {
        let p = self.editor.project();
        std::iter::once(id)
            .chain(p.tied(&p.open_sheet(), id))
            .filter_map(|x| p.find_clip(&p.open_sheet(), x))
            .filter(|&(ti, _)| {
                p.tracks(&p.open_sheet()).at(ti).kind == vidcut_project::model::TrackKind::Audio
            })
            .map(|(ti, ci)| p.tracks(&p.open_sheet()).at(ti).clips.at(ci))
            .map(|c| (c.start, c.end()))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    pub(crate) fn append(&mut self, media: &str, a: i64, b: i64) -> ClipId {
        let r = self.ok(json!({"method": "edit.append", "params": {"media": media, "range": format!("{a}f..{b}f")}}));
        ClipId::deserialize(&r.result["clip"]).unwrap()
    }

    pub(crate) fn append_on(&mut self, media: &str, track: &str, a: i64, b: i64) -> ClipId {
        let r = self.ok(json!({"method": "edit.append", "params": {"media": media, "track": track, "range": format!("{a}f..{b}f")}}));
        ClipId::deserialize(&r.result["clip"]).unwrap()
    }
}

pub(crate) fn track<'a>(p: &'a Project, sheet: &SheetId, place: &str) -> Option<TrackView<'a>> {
    let slot = TrackSlot::parse(place).ok()?;
    p.tracks(sheet).by_slot(slot)
}

pub(crate) fn track_mut<'a>(
    p: &'a mut Project,
    sheet: &SheetId,
    place: &str,
) -> Option<&'a mut Head> {
    let slot = TrackSlot::parse(place).ok()?;
    let at = p.tracks(sheet).index_of_slot(slot)?;
    Some(p.tracks_mut(sheet).head_mut(at))
}

pub(crate) fn rows_mut<'a>(
    p: &'a mut Project,
    sheet: &SheetId,
    place: &str,
) -> Option<TrackMut<'a>> {
    let slot = TrackSlot::parse(place).ok()?;
    let at = p.tracks(sheet).index_of_slot(slot)?;
    Some(p.tracks_mut(sheet).track_mut(at))
}

pub(crate) fn track_index(p: &Project, sheet: &SheetId, place: &str) -> Option<usize> {
    let slot = TrackSlot::parse(place).ok()?;
    p.tracks(sheet).index_of_slot(slot)
}

pub(crate) fn track_id(p: &Project, sheet: &SheetId, place: &str) -> Option<TrackId> {
    let slot = TrackSlot::parse(place).ok()?;
    p.tracks(sheet).id_of_slot(slot)
}

pub(crate) fn row(
    id: ClipId,
    start: i64,
    duration: i64,
    source_in: i64,
) -> (ClipId, i64, i64, i64) {
    (id, start, duration, source_in)
}

pub(crate) fn compound_tape(
    p: &Project,
    id: vidcut_project::model::TimelineId,
) -> Result<RenderPlan> {
    let mut alone = p.clone();
    vidcut_edit::ops::compound::open_pooled_id(&mut alone, id)?;
    let sheet_id = &alone.open_sheet();
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (
        vidcut_project::nesting::length(&alone, sheet_id, k),
        k.name.clone(),
    );
    if k.multicam {
        alone.tracks_mut(sheet_id).retain(|t| t.number() == 1);
    }
    let mut plan = vidcut_plan::render::flatten(&alone, sheet_id, 0, frames)?;
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub(crate) fn timeline_tape(
    p: &Project,
    id: vidcut_project::model::TimelineId,
) -> Result<RenderPlan> {
    let mut alone = p.clone();
    vidcut_edit::ops::timelines::open_id(&mut alone, id)?;
    let sheet_id = &alone.open_sheet();
    let name = alone
        .find_timeline(id)
        .map_or_else(|| id.to_string(), |t| t.name.clone());
    let frames = alone.end(sheet_id);
    let mut plan = vidcut_plan::render::flatten(&alone, sheet_id, 0, frames)?;
    plan.name = name;
    Ok(plan)
}
