pub(crate) mod export_page;
pub(crate) mod thumbnail_timeline;

use crate::bridge::{GuiChange, GuiState};
use std::path::{Path, PathBuf};
use vidcut_commands::GuiPanel;
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use vidcut_commands::{
    AutoPicks, EncodersListAnswer, ExportAnswer, ExportMediaPlan, ExportPlanAnswer, PlannedEncoder,
    PlannedOutput, PlannedPasses, ProjectCommand, Request,
};
use vidcut_commands::{
    ExportCommand, ImportMode, MediaAdd, MediaCommand, PresetsSave, TimelineCommand, TimelineImport,
};
use vidcut_project::export::notes::SpeechNote;
use vidcut_project::export::{
    AAC_BITRATE, AAC_BITRATES, AudioCodec, AudioSettings, Container, DataBurnIn, EncoderChoice,
    ExportOverride, ExportParams, ExportSettings, FirstPass, HdrMetadata, HdrMode, LevelsFrom,
    MoreOutput, MoreRefused, Multipass, OutputTrack, SubtitlesAs, UniqueAs, VideoCodec,
    VideoSettings, apply_overrides, validate,
};
use vidcut_project::model::{Bus, RenderJobId, SubtitleTrackRef, TrackView};
use vidcut_project::speech::{FindSpeech, SubtitleFormat};
use vidcut_project::time::{DurationSpec, Keyword, RangeSpec, TimeSpec};

use crate::bridge;
use crate::bridge::{JobId, JobInfo, JobKind, JobState};
use crate::controls::dialog::escape_cancels;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::panels::export::export_page::QueueStep;

pub(crate) use crate::controls::ask::{Ask, Dialogs, Picked, RfdDialogs};

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct PresetInfo {
    name: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    quick_export: bool,
    family: Option<String>,
    #[serde(default)]
    turns: bool,
    #[serde(default)]
    user: bool,
    settings: ExportSettings,
    #[serde(default)]
    unavailable: Option<String>,
}

impl PresetInfo {
    fn on(&self, timeline: (u32, u32)) -> Self {
        Self {
            settings: vidcut_settings::presets::turned(self.settings.clone(), self.turns, timeline),
            ..self.clone()
        }
    }
}

const DISK_CACHE_CAP: usize = 16;

#[derive(Default)]
pub(crate) struct ExportUi {
    presets: Vec<PresetInfo>,
    presets_ask: Option<Ask>,
    encodable: Option<EncodersListAnswer>,
    encodable_ask: Option<Ask>,
    quick: Option<Quick>,
    render: Option<Box<Render>>,
    render_wanted: bool,
    viewer_before: Option<vidcut_commands::ViewerMode>,
    selected: Vec<RenderJobId>,
    editing: Option<RenderJobId>,
    edit_wanted: Option<RenderJobId>,
    leave_edit: Option<crate::panels::export::export_page::LeaveEdit>,
    duplicate_paths: bool,
    filter_prompt: Option<crate::panels::export::export_page::FilterPrompt>,
    filter_asked: Option<(
        vidcut_project::model::TimelineId,
        vidcut_project::model::ClipFilter,
    )>,
    focus_name: bool,
    job_details: bool,
    show_all_projects: bool,
    review_before_upload: bool,
    other_queues: Vec<crate::bridge::ProjectQueue>,
    other_queues_ask: Option<Ask>,
    refresh_wanted: bool,
    pending_review: Vec<ReviewJob>,
    media_storage: Option<MediaStorage>,
    hide_clips: bool,
    clip_label: vidcut_commands::ClipLabel,
    strip: Option<crate::panels::export::thumbnail_timeline::Strip>,
    strip_focus: bool,
    queue: Option<crate::panels::export::export_page::QueueStep>,
    renaming: Option<crate::panels::export::export_page::Renaming>,
    starting: Option<Starting>,
    show_jobs: bool,
    jobs_seen: std::collections::HashMap<JobId, JobState>,
    jobs_glow_until: f64,
    jobs_failed_unseen: bool,
    otio: Option<Otio>,
    flatten: bool,
    import_name: String,
    warnings: Option<(String, Vec<String>)>,
    confirm_quit: bool,
    quit_confirmed: bool,
    disk_cache: vidcut_base::lru::Lru<PathBuf, (std::time::Instant, Option<u64>), DISK_CACHE_CAP>,
}

impl ExportUi {
    fn free_bytes_at(&mut self, dir: &Path) -> Option<u64> {
        let now = std::time::Instant::now();
        if let Some((at, free)) = self.disk_cache.get(dir)
            && now.duration_since(*at) < std::time::Duration::from_secs(2)
        {
            return *free;
        }
        let target = dir.ancestors().find(|p| p.exists()).unwrap_or(dir);
        let free = crate::bridge::ask().disk_free(target);
        self.disk_cache.insert(dir.to_path_buf(), (now, free));
        free
    }

    fn quick_open(&self) -> bool {
        self.quick.is_some()
    }

    fn close_quick(&mut self) {
        self.quick = None;
    }

    fn busy(&self) -> bool {
        self.starting.is_some()
    }

    pub(crate) fn switch_project(&mut self) {
        self.render = None;
        self.render_wanted = false;
        self.selected.clear();
        self.editing = None;
        self.edit_wanted = None;
        self.leave_edit = None;
        self.duplicate_paths = false;
        self.filter_prompt = None;
        self.filter_asked = None;
        self.queue = None;
        self.renaming = None;
        self.other_queues.clear();
        self.other_queues_ask = None;
        self.refresh_wanted = self.show_all_projects;
        self.pending_review.clear();
    }

    pub(crate) fn asking(&self, jobs: &[JobInfo]) -> bool {
        matches!(self.otio, Some(Otio::Choose(..) | Otio::Missing { .. }))
            || (self.confirm_quit && jobs.iter().any(JobInfo::unfinished))
            || matches!(
                self.queue,
                Some(QueueStep::ReRender { .. } | QueueStep::Replace { .. })
            )
            || self.leave_edit.is_some()
            || self.duplicate_paths
            || self.filter_prompt.is_some()
            || self.render.as_ref().is_some_and(|r| {
                matches!(r.preset_io, Some(PresetTransfer::ConfirmOverwrite { .. }))
            })
            || self.starting.as_ref().is_some_and(|s| {
                !s.offline.is_empty() || s.weights || (!s.existing.is_empty() && s.rename.is_none())
            })
    }
}

struct Quick {
    selected: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ReviewJob {
    pub(crate) job: RenderJobId,
    pub(crate) title: String,
    pub(crate) outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) struct StorageEntry {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MediaStorage {
    pub(crate) folder: PathBuf,
    pub(crate) selected: Option<PathBuf>,
    ready: bool,
    pub(crate) entries: Vec<StorageEntry>,
    pub(crate) error: Option<String>,
}

impl MediaStorage {
    fn open(folder: PathBuf, selected: Option<PathBuf>) -> Self {
        let mut s = Self {
            folder,
            selected,
            ..Self::default()
        };
        s.reload();
        s
    }

    fn reload(&mut self) {
        (self.entries, self.error) = match read_folder(&self.folder) {
            Ok(entries) => (entries, None),
            Err(_) => (Vec::new(), Some("Folder not found".into())),
        };
        if let Some(path) = self.selected.take() {
            let path = self.listed(&path).map_or(path, |e| e.path.clone());
            self.select(path);
        }
    }

    fn listed(&self, path: &Path) -> Option<&StorageEntry> {
        let same = self.entries.iter().find(|e| e.path == path);
        same.or_else(|| {
            let file = bridge::ask().canonical(path).ok()?;
            (self.entries.iter())
                .find(|e| bridge::ask().canonical(&e.path).is_ok_and(|p| p == file))
        })
    }

    fn select(&mut self, path: PathBuf) {
        self.ready = path.is_file();
        self.selected = Some(path);
    }

    fn look_again(&mut self) {
        if !self.ready && self.selected.as_ref().is_some_and(|p| p.is_file()) {
            self.reload();
        }
    }
}

fn read_folder(folder: &Path) -> std::io::Result<Vec<StorageEntry>> {
    let entry = |entry: std::fs::DirEntry| {
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        StorageEntry {
            path: entry.path(),
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir,
            size: meta.filter(|_| !is_dir).map_or(0, |m| m.len()),
        }
    };
    let mut entries: Vec<_> = std::fs::read_dir(folder)?.flatten().map(entry).collect();
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    Ok(entries)
}

fn storage_row(ui: &mut egui::Ui, height: f32, e: &StorageEntry, on: bool) -> egui::Response {
    let (name, size) = match e.is_dir {
        true => (format!("{}/", e.name), String::new()),
        false => (
            e.name.clone(),
            vidcut_project::export::format_file_size(e.size),
        ),
    };
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    resp.widget_info(|| {
        let what = format!("{name} {size}").trim_end().to_string();
        egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
    });
    let c = theme::colors();
    let (ink, faint) = if on {
        ui.painter().rect_filled(rect, 3.0, c.selection);
        (c.selected_text, c.selected_text)
    } else {
        if resp.hovered() {
            let fill = c.text.gamma_multiply(0.07);
            ui.painter().rect_filled(rect, 3.0, fill);
        }
        (c.text, c.text_dim)
    };
    let font = egui::TextStyle::Button.resolve(ui.style());
    let inner = rect.shrink2(egui::vec2(ui.spacing().button_padding.x, 0.0));
    let gap = ui.spacing().item_spacing.x;
    let mid = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
    let size = ui.painter().layout_no_wrap(size, font.clone(), faint);
    let room = inner.width() - size.size().x - gap;
    let shown = crate::controls::text::one_line(ui, &name, room, font, ink);
    crate::controls::text::full_on_hover(&resp, &shown, &name);
    let at = egui::pos2(inner.right() - size.size().x, mid(&size));
    ui.painter().galley(at, size, faint);
    let at = egui::pos2(inner.left(), mid(&shown));
    ui.painter().galley(at, shown, ink);
    resp
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum From {
    Quick,
    Page,
}

struct Starting {
    params: ExportParams,
    from: From,
    update: Option<Update>,
    picking: Option<Picked>,
    ask: Option<Ask>,
    weights: bool,
    offline: Vec<String>,
    check: Option<Ask>,
    existing: Vec<String>,
    rename: Option<Picked>,
}

pub(crate) struct Update {
    pub(crate) job: RenderJobId,
    pub(crate) next: Option<RenderJobId>,
}

impl Starting {
    fn request(&self) -> Request {
        match (self.from, &self.update) {
            (From::Quick, _) => Request::Export(ExportCommand::ExportStart(self.params.clone())),
            (From::Page, None) => Request::Export(ExportCommand::RenderAdd(self.params.clone())),
            (From::Page, Some(u)) => Request::Export(ExportCommand::RenderUpdate {
                job: u.job,
                export: self.params.clone(),
            }),
        }
    }
}

enum Otio {
    PickImport(Picked),
    Choose(PathBuf, String),
    Importing {
        ask: Ask,
        path: PathBuf,
        mode: ImportMode,
    },
    Missing {
        path: PathBuf,
        mode: ImportMode,
        message: String,
    },
    PickSearch {
        picked: Picked,
        path: PathBuf,
        mode: ImportMode,
    },
    PickExport(Picked, &'static str),
    Exporting(Ask),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Tab {
    Video,
    Audio,
    File,
}

pub(crate) struct Render {
    pub(crate) preset: String,
    base: ExportSettings,
    pub(crate) settings: ExportSettings,
    stashed_video: Option<VideoSettings>,
    pub(crate) range: String,
    pub(crate) timeline: String,
    pub(crate) sample_source: Option<PathBuf>,
    pub(crate) per_clip: bool,
    pub(crate) template: String,
    pub(crate) timeline_name: bool,
    pub(crate) source_names: bool,
    suffix: String,
    frame_count: bool,
    unique: Option<UniqueAs>,
    subfolder: String,
    no_timecode: bool,
    start_tc_on: bool,
    start_tc: String,
    timeline_effects: bool,
    source_resolution: bool,
    separate_folders: bool,
    commercial: bool,
    alt_offset: String,
    reel_folders: bool,
    clip_folders: bool,
    version_folders: bool,
    source_levels: u32,
    levels_from: LevelsFrom,
    pub(crate) name: String,
    pub(crate) folder: String,
    pub(crate) overwrite: bool,
    pub(crate) picking: Option<Picked>,
    plan: Option<Ask>,
    planned: Option<(std::result::Result<ExportParams, String>, u64)>,
    pub(crate) plan_result: Option<std::result::Result<ExportPlanAnswer, String>>,
    pub(crate) error: Option<String>,
    pub(crate) save: Option<SavePreset>,
    pub(crate) preset_io: Option<PresetTransfer>,
    subtitles: Option<SubtitlesAs>,
    subtitle_tracks: Vec<SubtitleTrackRef>,
    subtitle_format: SubtitleFormat,
    pub(crate) tab: Tab,
    pub(crate) more: Vec<MoreOutput>,
    pub(crate) output_tab: usize,
    pub(crate) filter: Option<vidcut_project::model::ClipFilter>,
    pub(crate) bpp_locked: bool,
    pub(crate) target_bpp: f64,
}

#[derive(Default)]
pub(crate) struct SavePreset {
    name: String,
    title: String,
    quick_export: bool,
    overwrite: bool,
    ask: Option<Ask>,
    error: Option<String>,
}

pub(crate) enum PresetTransfer {
    PickImport(Picked),
    Importing { ask: Ask, path: PathBuf },
    ConfirmOverwrite { path: PathBuf, message: String },
    PickExport(Picked, String),
    Exporting(Ask),
    Updating(Ask),
}

fn video_codecs(c: Container) -> &'static [VideoCodec] {
    use VideoCodec as V;
    match c {
        Container::Mp4 => &[V::H264, V::Hevc, V::Av1, V::Vp9],
        Container::Mov => &[V::H264, V::Hevc, V::Prores, V::Dnxhr],
        Container::Mkv => &[V::H264, V::Hevc, V::Av1, V::Vp9, V::Prores, V::Dnxhr],
        Container::Webm => &[V::Vp9, V::Av1],
        Container::Tiff => &[V::Tiff],
        Container::Exr => &[V::Exr],
        _ => &[],
    }
}

fn audio_codecs(c: Container) -> &'static [AudioCodec] {
    use AudioCodec as A;
    match c {
        Container::Mp4 => &[A::Aac, A::Opus, A::Mp3, A::Flac],
        Container::Mov => &[A::Aac, A::PcmS24, A::PcmS16],
        Container::Mkv => &[A::Aac, A::Opus, A::Flac, A::PcmS24, A::PcmS16, A::Mp3],
        Container::Webm | Container::Ogg => &[A::Opus],
        Container::M4a => &[A::Aac],
        Container::Mp3 => &[A::Mp3],
        Container::Flac => &[A::Flac],
        Container::Wav => &[A::PcmS24, A::PcmS16],
        Container::Tiff | Container::Exr => &[],
    }
}

#[cfg(windows)]
const GPU_ENCODERS: &[EncoderChoice] =
    &[EncoderChoice::Nvenc, EncoderChoice::Amf, EncoderChoice::Qsv];
#[cfg(target_os = "macos")]
const GPU_ENCODERS: &[EncoderChoice] = &[EncoderChoice::VideoToolbox];
#[cfg(not(any(windows, target_os = "macos")))]
const GPU_ENCODERS: &[EncoderChoice] = &[
    EncoderChoice::Nvenc,
    EncoderChoice::Vaapi,
    EncoderChoice::Qsv,
];

const CONTAINERS: [Container; 11] = [
    Container::Mp4,
    Container::Mov,
    Container::Mkv,
    Container::Webm,
    Container::Tiff,
    Container::Exr,
    Container::Wav,
    Container::Flac,
    Container::Mp3,
    Container::M4a,
    Container::Ogg,
];

fn profiles(c: VideoCodec) -> &'static [&'static str] {
    match c {
        VideoCodec::Prores => &["proxy", "lt", "standard", "hq", "4444", "xq"],
        VideoCodec::Dnxhr => &["lb", "sq", "hq", "hqx", "444"],
        VideoCodec::H264 => &["baseline", "main", "high"],
        VideoCodec::Hevc => &["main", "main10"],
        VideoCodec::Av1 | VideoCodec::Vp9 => &[],
        VideoCodec::Tiff => &vidcut_project::export::TIFF_PROFILES,
        VideoCodec::Exr => &vidcut_project::export::EXR_PROFILES,
    }
}

fn fixed_format(c: VideoCodec) -> bool {
    c.fixed_profile().is_some()
}

fn more_refused(why: vidcut_project::export::MoreRefused) -> &'static str {
    match why {
        MoreRefused::PerClip => "Additional outputs need Single Clip",
        MoreRefused::NoVideo => "Additional outputs need Export Video on",
        MoreRefused::Bypass => "Additional outputs need Bypass Re-encode off",
        MoreRefused::TwoRuns => "Additional outputs need Passes set to 1",
    }
}

fn usual_profile(c: VideoCodec, planned: Option<&PlannedEncoder>) -> String {
    let profile = match planned {
        Some(PlannedEncoder::Ready { profile, .. }) => profile.as_deref(),
        _ => None,
    };
    match c.fixed_profile().or(profile) {
        Some(p) => format!("default ({p})"),
        None => "default".to_string(),
    }
}

fn video_codec_name(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::H264 => "h264",
        VideoCodec::Hevc => "hevc",
        VideoCodec::Av1 => "av1",
        VideoCodec::Vp9 => "vp9",
        VideoCodec::Prores => "prores",
        VideoCodec::Dnxhr => "dnxhr",
        VideoCodec::Tiff => "tiff",
        VideoCodec::Exr => "exr",
    }
}

pub(super) fn audio_codec_name(c: AudioCodec) -> &'static str {
    match c {
        AudioCodec::Aac => "aac",
        AudioCodec::Opus => "opus",
        AudioCodec::Mp3 => "mp3",
        AudioCodec::Flac => "flac",
        AudioCodec::PcmS16 => "pcm_s16",
        AudioCodec::PcmS24 => "pcm_s24",
    }
}

fn encoder_name(e: EncoderChoice) -> &'static str {
    match e {
        EncoderChoice::Auto => "auto",
        EncoderChoice::Cpu => "cpu",
        EncoderChoice::Nvenc => "nvenc",
        EncoderChoice::Amf => "amf",
        EncoderChoice::Qsv => "qsv",
        EncoderChoice::Vaapi => "vaapi",
        EncoderChoice::VideoToolbox => "videotoolbox",
        EncoderChoice::Vulkan => "vulkan",
    }
}

fn first_pass_name(f: FirstPass) -> &'static str {
    match f {
        FirstPass::Fast => "fast",
        FirstPass::Full => "full",
    }
}

fn multipass_name(m: Multipass) -> &'static str {
    match m {
        Multipass::Quarter => "quarter",
        Multipass::Full => "full",
    }
}

fn lossy(a: AudioCodec) -> bool {
    matches!(a, AudioCodec::Aac | AudioCodec::Opus | AudioCodec::Mp3)
}

fn usual_bitrate(a: AudioCodec) -> u64 {
    a.default_bitrate().unwrap_or(AAC_BITRATE)
}

fn fit_codecs(s: &mut ExportSettings) {
    if s.container.audio_only() {
        s.video = None;
    }
    if let Some(v) = &mut s.video {
        let ok = video_codecs(s.container);
        if !ok.contains(&v.codec) {
            v.codec = ok[0];
            v.profile = None;
            v.filename_digits = None;
            v.first_frame = None;
            v.compression_level = None;
            fit_quality(v);
            if fixed_format(v.codec) {
                v.bit_depth = None;
            }
        }
        if v.image_bits().is_some() {
            if !matches!(v.hdr_metadata, HdrMetadata::Auto | HdrMetadata::None) {
                v.hdr_metadata = HdrMetadata::Auto;
            }
            v.mastering_display = None;
            v.max_cll = None;
            v.hdr_values = Default::default();
            v.manual_hdr = Default::default();
        }
    }
    if s.container.image_sequence() {
        s.audio = None;
    }
    if let Some(a) = &mut s.audio {
        if s.container.audio_only() {
            a.tracks.truncate(1);
        }
        let ok = audio_codecs(s.container);
        if !ok.contains(&a.codec) {
            a.codec = ok[0];
            let (low, high) = bit_rates(a.codec).into_inner();
            let rate = a.bitrate.unwrap_or(usual_bitrate(a.codec));
            a.bitrate = lossy(a.codec).then_some(rate.clamp(low, high));
            fit_rate(a);
        }
    }
}

fn fit_rate(a: &mut AudioSettings) {
    let codec = a.codec;
    a.sample_rate = (a.sample_rate).filter(|r| codec.rates().is_none_or(|ok| ok.contains(r)));
}

fn fit_quality(v: &mut VideoSettings) {
    v.quality = v.quality.map(|q| q.min(v.codec.worst_quality()));
}

fn bit_rates(codec: AudioCodec) -> std::ops::RangeInclusive<u64> {
    match codec {
        AudioCodec::Aac => AAC_BITRATES,
        _ => 32_000..=512_000,
    }
}

fn diff_overrides(base: &ExportSettings, settings: &ExportSettings) -> Vec<ExportOverride> {
    let mut out = Vec::new();
    if base.container != settings.container {
        out.push(ExportOverride::Container(settings.container));
    }
    if base.declick != settings.declick {
        out.push(ExportOverride::Declick(settings.declick));
    }
    if base.render_speed != settings.render_speed {
        out.push(ExportOverride::RenderSpeed(settings.render_speed));
    }
    match (&base.video, &settings.video) {
        (Some(b), Some(s)) => {
            if b.codec != s.codec {
                out.push(ExportOverride::VideoCodec(s.codec));
            }
            if b.encoder != s.encoder {
                out.push(ExportOverride::VideoEncoder(s.encoder));
            }
            if b.quality != s.quality {
                out.push(ExportOverride::VideoQuality(s.quality));
            }
            if b.bitrate != s.bitrate {
                out.push(ExportOverride::VideoBitrate(s.bitrate));
            }
            if b.speed != s.speed {
                out.push(ExportOverride::VideoSpeed(s.speed.clone()));
            }
            if b.profile != s.profile {
                out.push(ExportOverride::VideoProfile(s.profile.clone()));
            }
            if b.bit_depth != s.bit_depth {
                out.push(ExportOverride::VideoBitDepth(s.bit_depth));
            }
            if b.width != s.width {
                out.push(ExportOverride::VideoWidth(s.width));
            }
            if b.height != s.height {
                out.push(ExportOverride::VideoHeight(s.height));
            }
            if b.hdr != s.hdr {
                out.push(ExportOverride::VideoHdr(s.hdr));
            }
            if b.passes != s.passes {
                out.push(ExportOverride::VideoPasses(s.passes));
            }
            if b.first_pass != s.first_pass {
                out.push(ExportOverride::VideoFirstPass(s.first_pass));
            }
            if b.multipass != s.multipass {
                out.push(ExportOverride::VideoMultipass(s.multipass));
            }
            if b.lookahead != s.lookahead {
                out.push(ExportOverride::VideoLookahead(s.lookahead));
            }
            if b.hdr_metadata != s.hdr_metadata {
                out.push(ExportOverride::VideoHdrMetadata(s.hdr_metadata));
            }
            if b.mastering_display != s.mastering_display {
                out.push(ExportOverride::VideoMasteringDisplay(
                    s.mastering_display.clone(),
                ));
            }
            if b.max_cll != s.max_cll {
                out.push(ExportOverride::VideoMaxCll(s.max_cll.clone()));
            }
            if b.hdr_values != s.hdr_values {
                out.push(ExportOverride::VideoHdrValues(s.hdr_values));
            }
            if b.manual_hdr != s.manual_hdr {
                let (bm, sm) = (&b.manual_hdr, &s.manual_hdr);
                if bm.embed != sm.embed {
                    out.push(ExportOverride::VideoManualHdrEmbed(sm.embed));
                }
                if bm.dolby_vision_display != sm.dolby_vision_display {
                    out.push(ExportOverride::VideoManualHdrDolbyVisionDisplay(
                        sm.dolby_vision_display,
                    ));
                }
                if bm.hdr10plus != sm.hdr10plus {
                    out.push(ExportOverride::VideoManualHdrHdr10plus(sm.hdr10plus));
                }
                if bm.primaries != sm.primaries {
                    out.push(ExportOverride::VideoManualHdrPrimaries(sm.primaries));
                }
                if bm.max_nits != sm.max_nits {
                    out.push(ExportOverride::VideoManualHdrMaxNits(sm.max_nits));
                }
                if bm.min_nits != sm.min_nits {
                    out.push(ExportOverride::VideoManualHdrMinNits(sm.min_nits));
                }
                if bm.max_cll != sm.max_cll {
                    out.push(ExportOverride::VideoManualHdrMaxCll(sm.max_cll));
                }
                if bm.max_fall != sm.max_fall {
                    out.push(ExportOverride::VideoManualHdrMaxFall(sm.max_fall));
                }
            }
            if b.alpha != s.alpha {
                out.push(ExportOverride::VideoAlpha(s.alpha));
            }
            if b.alpha_mode != s.alpha_mode {
                out.push(ExportOverride::VideoAlphaMode(s.alpha_mode));
            }
            if b.filename_digits != s.filename_digits {
                out.push(ExportOverride::VideoFilenameDigits(s.filename_digits));
            }
            if b.first_frame != s.first_frame {
                out.push(ExportOverride::VideoFirstFrame(s.first_frame));
            }
            if b.compression_level != s.compression_level {
                out.push(ExportOverride::VideoCompressionLevel(s.compression_level));
            }
            if b.bypass_reencode != s.bypass_reencode {
                out.push(ExportOverride::VideoBypassReencode(s.bypass_reencode));
            }
            if b.use_proxy_media != s.use_proxy_media {
                out.push(ExportOverride::VideoUseProxyMedia(s.use_proxy_media));
            }
            if b.flat_pass != s.flat_pass {
                out.push(ExportOverride::VideoFlatPass(s.flat_pass));
            }
            if b.force_debayer_highest_quality != s.force_debayer_highest_quality {
                out.push(ExportOverride::VideoForceDebayerHighestQuality(
                    s.force_debayer_highest_quality,
                ));
            }
        }
        (b, s) if b != s => out.push(ExportOverride::Video(s.clone().map(Box::new))),
        _ => {}
    }
    match (&base.audio, &settings.audio) {
        (Some(b), Some(s)) => {
            if b.codec != s.codec {
                out.push(ExportOverride::AudioCodec(s.codec));
            }
            if b.bitrate != s.bitrate {
                out.push(ExportOverride::AudioBitrate(s.bitrate));
            }
            if b.sample_rate != s.sample_rate {
                out.push(ExportOverride::AudioSampleRate(s.sample_rate));
            }
            if b.tracks != s.tracks {
                out.push(ExportOverride::AudioTracks(s.tracks.clone()));
            }
            if b.loudness != s.loudness {
                out.push(ExportOverride::AudioLoudness(s.loudness));
            }
        }
        (b, s) if b != s => out.push(ExportOverride::Audio(s.clone().map(Box::new))),
        _ => {}
    }
    out
}

fn command(project: &Path, p: &ExportParams) -> String {
    let mut params = p.clone();
    params.background = false;
    let request = Request::Export(ExportCommand::ExportStart(params));
    bridge::ask()
        .command_line(project, &request)
        .unwrap_or_default()
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub(crate) fn foreign_job_target(
    other: &crate::bridge::ProjectQueue,
    j: &vidcut_project::model::RenderJob,
) -> (PathBuf, bool) {
    let mut params = j.export.clone();
    if params.output.is_relative()
        && let Some(dir) = other.project.parent()
    {
        params.output = dir.join(&params.output);
    }
    let tl = other.timelines.get(&j.timeline).map(String::as_str);
    bridge::ask().job_target(&params, (j.timeline, tl), None, None)
}

pub(crate) fn show_location(live: &bridge::Bridge, path: &Path, is_dir: bool) {
    if is_dir && !path.is_dir() {
        let target = path.ancestors().find(|a| a.is_dir()).unwrap_or(path);
        live.reveal_file(target.to_path_buf());
    } else {
        live.reveal_file(path.to_path_buf());
    }
}

fn approve_pending_reviews(
    pending: &mut Vec<ReviewJob>,
    job: Option<RenderJobId>,
) -> std::result::Result<(), String> {
    match job {
        None => {
            pending.clear();
            Ok(())
        }
        Some(id) => {
            let before = pending.len();
            pending.retain(|r| r.job != id);
            if pending.len() == before {
                return Err(format!("no pending review for {id}"));
            }
            Ok(())
        }
    }
}

fn job_paths(j: &JobInfo) -> Option<&Path> {
    match j.params.as_ref() {
        Request::Export(vidcut_commands::ExportCommand::ExportStart(p)) if p.per_clip => {
            Some(p.output.as_path())
        }
        _ => j.outputs.first().map(|o| o.path.as_path()),
    }
}

impl Render {
    fn new(preset: &PresetInfo, name: String, folder: String) -> Self {
        Self {
            preset: preset.name.clone(),
            base: preset.settings.clone(),
            settings: preset.settings.clone(),
            stashed_video: None,
            range: String::new(),
            timeline: String::new(),
            sample_source: None,
            per_clip: false,
            template: CLIP_NAME.into(),
            timeline_name: false,
            source_names: false,
            suffix: String::new(),
            frame_count: true,
            unique: None,
            subfolder: String::new(),
            no_timecode: false,
            start_tc_on: false,
            start_tc: "01:00:00:00".into(),
            timeline_effects: false,
            source_resolution: false,
            separate_folders: false,
            commercial: false,
            alt_offset: String::new(),
            reel_folders: false,
            clip_folders: false,
            version_folders: false,
            source_levels: 0,
            levels_from: LevelsFrom::Tail,
            name,
            folder,
            overwrite: false,
            picking: None,
            plan: None,
            planned: None,
            plan_result: None,
            error: None,
            save: None,
            preset_io: None,
            subtitles: None,
            subtitle_tracks: Vec::new(),
            subtitle_format: SubtitleFormat::Srt,
            tab: Tab::Video,
            more: Vec::new(),
            output_tab: 0,
            filter: None,
            bpp_locked: false,
            target_bpp: 0.15,
        }
    }

    fn use_preset(&mut self, preset: &PresetInfo) {
        let rate = (self.settings.audio.as_ref())
            .filter(|a| a.codec == AudioCodec::Aac)
            .and_then(|a| a.bitrate);
        self.preset = preset.name.clone();
        self.base = preset.settings.clone();
        self.settings = preset.settings.clone();
        if let Some(a) = self.settings.audio.as_mut()
            && a.codec == AudioCodec::Aac
            && a.bitrate.is_none()
        {
            a.bitrate = rate;
        }
        self.stashed_video = None;
        self.bpp_locked = false;
    }

    fn changed(&self) -> bool {
        let mut base = self.base.clone();
        if let (Some(b), Some(s)) = (base.audio.as_mut(), self.settings.audio.as_ref())
            && b.codec == AudioCodec::Aac
            && b.bitrate.is_none()
        {
            b.bitrate = s.bitrate;
        }
        self.settings != base
    }

    fn load_job(
        &mut self,
        preset: &PresetInfo,
        e: &ExportParams,
        shown: Option<SubtitleTrackRef>,
    ) -> std::result::Result<(), String> {
        let mut settings = e
            .settings
            .clone()
            .unwrap_or_else(|| preset.settings.clone());
        apply_overrides(&mut settings, &e.set).map_err(|x| x.message)?;
        let ext = e.output.extension().and_then(|x| x.to_str());
        if !e.per_clip
            && let Some(c) = ext.and_then(Container::from_extension)
        {
            settings.container = c;
        }
        if let Some(encoder) = e.encoder
            && let Some(v) = settings.video.as_mut()
        {
            v.encoder = encoder;
        }
        if e.audio_only || settings.container.audio_only() {
            settings.video = None;
        }
        self.preset = preset.name.clone();
        self.base = preset.settings.clone();
        self.settings = settings;
        self.stashed_video = None;
        self.bpp_locked = false;
        self.per_clip = e.per_clip;
        self.template = e.name.clone().unwrap_or_else(|| CLIP_NAME.into());
        self.timeline_name = e.timeline_name;
        self.source_names = e.source_names;
        self.suffix = e.suffix.clone().unwrap_or_default();
        self.frame_count = !e.no_frame_count;
        self.unique = e.unique;
        self.subfolder = e.subfolder.clone().unwrap_or_default();
        self.no_timecode = e.no_timecode;
        self.start_tc_on = e.start_tc.is_some();
        self.start_tc = e
            .start_tc
            .as_ref()
            .map_or_else(|| "01:00:00:00".into(), ToString::to_string);
        self.timeline_effects = e.timeline_effects;
        self.source_resolution = e.source_resolution;
        self.separate_folders = e.separate_folders;
        self.commercial = e.commercial;
        self.alt_offset = (e.alt_offset.as_ref()).map_or_else(String::new, |d| d.to_string());
        self.reel_folders = e.reel_folders;
        self.clip_folders = e.clip_folders;
        self.version_folders = e.version_folders;
        self.source_levels = e.source_levels;
        self.levels_from = e.levels_from;
        let known_ext = ext.and_then(Container::from_extension);
        match (e.per_clip, e.timeline_name && known_ext.is_none()) {
            (true, _) | (false, true) => self.folder = e.output.display().to_string(),
            (false, false) => {
                if !e.timeline_name {
                    let stem = match known_ext {
                        Some(_) => e.output.file_stem(),
                        None => e.output.file_name(),
                    };
                    if let Some(stem) = stem {
                        self.name = stem.to_string_lossy().into_owned();
                    }
                }
                if let Some(folder) = e.output.parent() {
                    self.folder = folder.display().to_string();
                }
            }
        }
        self.overwrite = e.overwrite;
        self.subtitles = match (&e.subtitles, e.subtitles_as) {
            (_, Some(how)) => Some(how),
            (Some(_), None) => Some(SubtitlesAs::File),
            (None, None) => None,
        };
        self.subtitle_tracks = match (&e.subtitles, e.subtitles_as) {
            (Some(tracks), _) => tracks.clone(),
            (None, Some(_)) => shown.into_iter().collect(),
            (None, None) => Vec::new(),
        };
        self.subtitle_format = e.subtitle_format.unwrap_or(SubtitleFormat::Srt);
        self.more = e.more_outputs.clone();
        self.output_tab = 0;
        self.error = None;
        self.save = None;
        Ok(())
    }

    fn add_output(&mut self) {
        if self.settings.video.is_none() {
            let c = self.settings.container;
            self.settings.video = (self.stashed_video.take())
                .or(self.base.video.clone())
                .or(Some(new_video(c)));
            fit_codecs(&mut self.settings);
        }
        self.more.push(MoreOutput::default());
    }

    fn output(&self) -> PathBuf {
        let folder = PathBuf::from(self.folder.trim());
        let name = self.name.trim();
        match (self.per_clip, self.timeline_name, name.is_empty()) {
            (true, _, _) => folder,
            (false, true, _) => {
                let stem = if self.timeline.trim().is_empty() {
                    "Timeline".to_string()
                } else {
                    vidcut_project::export::names::sanitize(self.timeline.trim())
                };
                folder.join(format!("{stem}.{}", self.settings.container.extension()))
            }
            (false, false, true) => PathBuf::new(),
            (false, false, false) => {
                folder.join(format!("{name}.{}", self.settings.container.extension()))
            }
        }
    }

    fn clip_names(&self, p: &mut ExportParams) -> std::result::Result<(), String> {
        p.per_clip = true;
        if self.source_names {
            p.source_names = true;
        } else {
            if self.template != CLIP_NAME {
                p.name = Some(self.template.clone());
            }
            if !self.suffix.is_empty() {
                p.suffix = Some(self.suffix.clone());
            }
            if !self.frame_count {
                p.no_frame_count = true;
            }
        }
        p.unique = self.unique;
        if !self.subfolder.trim().is_empty() {
            p.subfolder = Some(self.subfolder.trim().to_string());
        }
        p.timeline_effects = self.timeline_effects;
        p.source_resolution = self.source_resolution;
        p.separate_folders = self.separate_folders && !self.commercial;
        if self.commercial {
            p.commercial = true;
            if !self.alt_offset.trim().is_empty() {
                p.alt_offset =
                    Some(DurationSpec::parse(self.alt_offset.trim()).map_err(|e| e.to_string())?);
            }
            p.reel_folders = self.reel_folders;
            p.clip_folders = self.clip_folders;
            p.version_folders = self.version_folders;
        }
        if self.source_levels > 0 {
            p.source_levels = self.source_levels;
            p.levels_from = self.levels_from;
        }
        Ok(())
    }

    fn try_params(&self) -> std::result::Result<ExportParams, String> {
        let path = self.output();
        let mut p = ExportParams::new(path.clone());
        p.preset = Some(self.preset.clone());
        let (mut base, mut settings) = (self.base.clone(), self.settings.clone());
        if settings.video.is_none() && base.video.is_some() {
            p.audio_only = true;
            base.video = None;
            settings.video = None;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Container::from_extension);
        if !self.per_clip && ext == Some(settings.container) {
            base.container = settings.container;
        }
        if !self.per_clip
            && !settings.container.image_sequence()
            && let Some(v) = settings.video.as_mut()
        {
            v.filename_digits = None;
        }
        if self.per_clip
            && self.source_resolution
            && let Some(v) = settings.video.as_mut()
        {
            v.width = base.video.as_ref().and_then(|b| b.width);
            v.height = base.video.as_ref().and_then(|b| b.height);
        }
        p.set = diff_overrides(&base, &settings);
        if !self.range.is_empty() {
            p.range = Some(RangeSpec::parse(&self.range).map_err(|e| e.to_string())?);
        }
        if self.per_clip {
            self.clip_names(&mut p)?;
            p.clip_filter = self.filter.clone();
        } else {
            p.timeline_name = self.timeline_name;
            if !self.suffix.is_empty() {
                p.suffix = Some(self.suffix.clone());
            }
            if !self.subfolder.trim().is_empty() {
                p.subfolder = Some(self.subfolder.trim().to_string());
            }
            p.no_timecode = self.no_timecode;
            if self.start_tc_on && !self.start_tc.trim().is_empty() {
                p.start_tc =
                    Some(TimeSpec::parse(self.start_tc.trim()).map_err(|e| e.to_string())?);
            }
        }
        p.overwrite = self.overwrite;
        if let Some(how) = self.subtitles {
            if !self.subtitle_tracks.is_empty() {
                p.subtitles = Some(self.subtitle_tracks.clone());
                if how != SubtitlesAs::File {
                    p.subtitles_as = Some(how);
                } else if self.subtitle_format != SubtitleFormat::Srt {
                    p.subtitle_format = Some(self.subtitle_format);
                }
            } else if how == SubtitlesAs::Burn {
                p.subtitles_as = Some(how);
            }
        }
        p.more_outputs = self.more.clone();
        Ok(p)
    }

    #[cfg(test)]
    fn params(&self) -> ExportParams {
        self.try_params().expect("valid render params")
    }
}

fn size_of(p: &PresetInfo) -> String {
    p.settings
        .video
        .as_ref()
        .and_then(|v| v.height.map(|h| format!("{h}p")))
        .unwrap_or_else(|| "timeline size".into())
}

pub(crate) struct ExportEnv<'a> {
    pub(crate) project: Option<&'a vidcut_project::model::Project>,
    pub(crate) project_path: Option<&'a Path>,
    pub(crate) project_folder: Option<PathBuf>,
    pub(crate) folders: &'a crate::controls::folders::Folders,
    pub(crate) jobs: &'a [JobInfo],
    pub(crate) viewer: vidcut_commands::ViewerMode,
    pub(crate) timeline_pos: i64,
    pub(crate) pool_bin: &'a str,
    pub(crate) owner: Option<eframe::wgpu::rwh::RawWindowHandle>,
    pub(crate) pickers: &'a dyn Dialogs,
}

impl ExportEnv<'_> {
    pub(super) fn exports_folder(&self) -> PathBuf {
        self.folders
            .get(crate::controls::folders::Kind::Exports)
            .or_else(|| self.project_folder.clone())
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

#[derive(Default)]
pub(crate) struct ExportOut {
    pub(crate) send: Vec<Request>,
    pub(crate) say: Option<String>,
    pub(crate) remember_exports: Option<PathBuf>,
    pub(crate) refresh_presets: Option<egui::Context>,
}

impl ExportOut {
    pub(crate) fn push_batch(&mut self, commands: Vec<Request>) {
        let mut iter = commands.into_iter();
        let Some(first) = iter.next() else {
            return;
        };
        if iter.len() == 0 {
            self.send.push(first);
        } else {
            let commands = std::iter::once(first).chain(iter).collect();
            self.send.push(Request::Project(ProjectCommand::Apply {
                commands,
                label: None,
            }));
        }
    }
}

impl ExportUi {
    pub(crate) fn open_quick_export(&mut self, ctx: &egui::Context, live: &bridge::Bridge) {
        self.refresh_presets(ctx, live);
        self.quick = Some(Quick {
            selected: None,
            error: None,
        });
    }

    pub(super) fn want_render_settings(&mut self, ctx: &egui::Context, live: &bridge::Bridge) {
        if self.presets.is_empty() && self.presets_ask.is_none() {
            self.refresh_presets(ctx, live);
        }
        if self.render.is_none() {
            self.render_wanted = true;
        }
    }

    pub(crate) fn refresh_presets(&mut self, ctx: &egui::Context, live: &bridge::Bridge) {
        self.presets_ask = Some(Ask::send_request(
            live,
            ctx,
            Request::Project(ProjectCommand::PresetsList {}),
        ));
        self.encodable_ask = Some(Ask::send_request(
            live,
            ctx,
            Request::Project(ProjectCommand::EncodersList { refresh: false }),
        ));
    }

    pub(super) fn project_stem(env: &ExportEnv<'_>) -> String {
        env.project_path
            .and_then(|p| p.file_stem())
            .map_or("export".into(), |s| s.to_string_lossy().into_owned())
    }

    fn animated_track(env: &ExportEnv<'_>) -> Option<(SubtitleTrackRef, String)> {
        let p = env.project?;
        let tracks = p.subtitles(&p.open_sheet());
        let at = tracks.iter().position(|t| t.shown)?;
        let t = &tracks[at];
        let words = t.style.words.is_some() && t.cues.iter().any(|c| c.has_times());
        words.then(|| (SubtitleTrackRef::Id(t.id), t.display_name(at)))
    }

    pub(crate) fn export_windows(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
    ) -> ExportOut {
        let mut out = ExportOut::default();
        if let Some(ask) = &self.presets_ask
            && let Some(r) = ask.take()
        {
            self.presets_ask = None;
            match r {
                Ok(r) => match &r.result {
                    vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::PresetsList(list),
                    ) => {
                        self.presets = list
                            .iter()
                            .map(|p| PresetInfo {
                                name: p.name.clone(),
                                title: p.title.clone(),
                                description: p.description.clone(),
                                quick_export: p.quick_export,
                                family: p.family.clone(),
                                turns: p.turns,
                                user: p.user,
                                settings: p.settings.clone(),
                                unavailable: p.unavailable.clone(),
                            })
                            .collect();
                    }
                    _ => self.presets = Vec::new(),
                },
                Err(e) => out.say = Some(format!("presets: {}", e.message)),
            }
        }
        if let Some(ask) = &self.encodable_ask
            && let Some(r) = ask.take()
        {
            self.encodable_ask = None;
            match r {
                Ok(r) => {
                    if let vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::EncodersList(e),
                    ) = r.result
                    {
                        self.encodable = Some(*e);
                    }
                }
                Err(e) => out.say = Some(format!("encoders: {}", e.message)),
            }
        }
        if self.render_wanted && !self.presets.is_empty() {
            self.render_wanted = false;
            let preset = self
                .presets
                .iter()
                .find(|p| p.name == "h265-master")
                .unwrap_or(&self.presets[0])
                .clone();
            let folder = env.exports_folder().display().to_string();
            let size = env
                .project
                .map_or((1920, 1080), |p| (p.width(), p.height()));
            let mut render = Render::new(&preset.on(size), Self::project_stem(env), folder);
            if let Some((track, _)) = Self::animated_track(env) {
                render.subtitles = Some(SubtitlesAs::Burn);
                render.subtitle_tracks = vec![track];
            }
            self.render = Some(Box::new(render));
        }
        if let Some(ask) = &self.other_queues_ask
            && let Some(r) = ask.take()
        {
            self.other_queues_ask = None;
            match r {
                Ok(r) => match &r.result {
                    vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::RenderList(
                        list,
                    )) => {
                        let current = env.project_path.map(|p| {
                            bridge::ask()
                                .canonical(p)
                                .unwrap_or_else(|_| p.to_path_buf())
                        });
                        self.other_queues = list
                            .projects
                            .clone()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|q| Some(&q.project) != current.as_ref())
                            .collect();
                    }
                    _ => self.other_queues.clear(),
                },
                Err(e) => out.say = Some(format!("render queue: {}", e.message)),
            }
        }
        if std::mem::take(&mut self.refresh_wanted) {
            self.refresh_render_queue(ctx, live, env);
        }
        self.quick_window(ctx, env);
        self.starting(sheet_id, ctx, live, env, &mut out);
        self.review_window(ctx, live, env);
        self.media_storage_window(ctx, live, env, &mut out);
        self.otio_windows(sheet_id, ctx, live, env, &mut out);
        self.quit_window(ctx, env);
        out
    }

    pub(super) fn refresh_render_queue(
        &mut self,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
    ) {
        if self.show_all_projects && env.project.is_some() {
            self.other_queues_ask = Some(Ask::send_request(
                live,
                ctx,
                Request::Export(ExportCommand::RenderList { all_projects: true }),
            ));
        } else {
            self.other_queues.clear();
            self.other_queues_ask = None;
        }
        if let Some(d) = &mut self.render {
            d.planned = None;
        }
        if let Some(ms) = &mut self.media_storage {
            ms.reload();
        }
    }

    pub(super) fn reveal_target(&mut self, path: &Path, is_dir: bool, env: &ExportEnv<'_>) {
        let (folder, selected) = if is_dir || path.is_dir() {
            (path.to_path_buf(), None)
        } else {
            let dir = path
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .map_or_else(|| env.exports_folder(), Path::to_path_buf);
            (dir, Some(path.to_path_buf()))
        };
        self.open_media_storage(folder, selected);
    }

    fn reveal_path(&mut self, path: &Path, env: &ExportEnv<'_>) {
        self.reveal_target(path, path.is_dir(), env);
    }

    pub(super) fn queue_job_target(
        j: &vidcut_project::model::RenderJob,
        env: &ExportEnv<'_>,
    ) -> (PathBuf, bool) {
        let recorded: Option<Vec<PathBuf>> = env
            .jobs
            .iter()
            .rev()
            .find(|info| info.render == Some(j.id) && !info.outputs.is_empty())
            .map(|info| info.outputs.iter().map(|o| o.path.clone()).collect());
        let mut params = j.export.clone();
        if params.output.is_relative()
            && let Some(dir) = env.project_folder.clone()
        {
            params.output = dir.join(&params.output);
        }
        bridge::ask().job_target(
            &params,
            (j.timeline, None),
            env.project,
            recorded.as_deref(),
        )
    }

    pub(crate) fn reveal_queue_job(
        &mut self,
        job: RenderJobId,
        env: &ExportEnv<'_>,
    ) -> std::result::Result<(), String> {
        let Some(p) = env.project else {
            return Err("Open a project first".into());
        };
        let Some(j) = p.queue.iter().find(|j| j.id == job).cloned() else {
            return Err(format!("no render job {job}"));
        };
        let (path, is_dir) = Self::queue_job_target(&j, env);
        self.reveal_target(&path, is_dir, env);
        Ok(())
    }

    fn review_window(&mut self, ctx: &egui::Context, live: &bridge::Bridge, env: &ExportEnv<'_>) {
        if self.pending_review.is_empty() {
            return;
        }
        let items = self.pending_review.clone();
        let mut open = true;
        let mut close = false;
        let mut approve: Vec<RenderJobId> = Vec::new();
        let mut approve_all = false;
        let mut reveal: Option<PathBuf> = None;
        crate::controls::dialog::window(ctx, "Review Before Upload", &mut open, |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for item in &items {
                        ui.group(|ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new(&item.title).strong());
                            for path in &item.outputs {
                                ui.add(
                                    egui::Label::new(dim(path.display().to_string())).truncate(),
                                );
                            }
                            ui.horizontal(|ui| {
                                if let Some(first) = item.outputs.first() {
                                    if ui.small_button("Open Output").clicked() {
                                        live.open_file(first.clone());
                                    }
                                    if ui.small_button("Reveal in Media Storage").clicked() {
                                        reveal = Some(first.clone());
                                    }
                                }
                                if ui.small_button("Approve").clicked() {
                                    approve.push(item.job);
                                }
                            });
                        });
                    }
                });
            crate::controls::dialog::footer(ui, |ui| {
                approve_all = crate::controls::dialog::main_button(ui, "Approve All", true);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        if let Some(path) = reveal {
            self.reveal_path(&path, env);
        }
        if approve_all || !open || close {
            self.pending_review.clear();
        } else if !approve.is_empty() {
            self.pending_review.retain(|r| !approve.contains(&r.job));
        }
    }

    fn media_storage_window(
        &mut self,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        out: &mut ExportOut,
    ) {
        let Some(mut ms) = self.media_storage.take() else {
            return;
        };
        let mut open = true;
        let mut add_path: Option<PathBuf> = None;
        let mut close = false;
        crate::controls::dialog::tool_window(
            ctx,
            "Media Storage",
            &mut open,
            [560.0, 440.0],
            |ui| {
                ui.horizontal(|ui| {
                    let up = ms.folder.parent().map(Path::to_path_buf);
                    if ui
                        .add_enabled(up.is_some(), egui::Button::new("Up"))
                        .clicked()
                        && let Some(parent) = up
                    {
                        ms.folder = parent;
                        ms.selected = None;
                        ms.reload();
                    }
                    if ui.button("Refresh").clicked() {
                        ms.reload();
                    }
                    if ui.button("Open File Location").clicked() {
                        let target = ms.selected.as_deref().unwrap_or(ms.folder.as_path());
                        live.reveal_file(target.to_path_buf());
                    }
                    ui.add(egui::Label::new(dim(ms.folder.display().to_string())).truncate());
                });
                ui.separator();
                ms.look_again();
                if ms.selected.is_some() && !ms.ready {
                    crate::controls::dialog::note(ui, "File not rendered yet");
                }
                if let Some(err) = &ms.error {
                    crate::controls::dialog::warn(ui, err.clone());
                } else if ms.entries.is_empty() {
                    crate::controls::dialog::note(ui, "Empty folder");
                } else {
                    let mut open_dir: Option<PathBuf> = None;
                    let mut picked: Option<PathBuf> = None;
                    let height = ui.spacing().interact_size.y;
                    egui::ScrollArea::vertical()
                        .max_height(310.0)
                        .auto_shrink([false, false])
                        .show_rows(ui, height, ms.entries.len(), |ui, range| {
                            for e in &ms.entries[range] {
                                let on = ms.selected.as_ref() == Some(&e.path);
                                let resp = storage_row(ui, height, e, on);
                                if resp.clicked() {
                                    if e.is_dir {
                                        open_dir = Some(e.path.clone());
                                    } else {
                                        picked = Some(e.path.clone());
                                    }
                                }
                                if resp.double_clicked() && !e.is_dir {
                                    live.open_file(e.path.clone());
                                }
                            }
                        });
                    if let Some(path) = picked {
                        ms.select(path);
                    }
                    if let Some(dir) = open_dir {
                        ms.folder = dir;
                        ms.selected = None;
                        ms.reload();
                    }
                }
                let file_ready = ms.selected.is_some() && ms.ready;
                let has_project = env.project.is_some();
                crate::controls::dialog::footer(ui, |ui| {
                    if crate::controls::dialog::main_button(
                        ui,
                        "Add to Media Pool",
                        file_ready && has_project,
                    ) {
                        add_path = ms.selected.clone();
                    }
                    if ui
                        .add_enabled(file_ready, egui::Button::new("Open"))
                        .clicked()
                        && let Some(p) = &ms.selected
                    {
                        live.open_file(p.clone());
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            },
        );
        if let Some(path) = add_path {
            out.send
                .push(Request::Media(MediaCommand::MediaAdd(MediaAdd::new(vec![
                    path,
                ]))));
        }
        if open && !close {
            self.media_storage = Some(ms);
        }
    }

    fn quick_window(&mut self, ctx: &egui::Context, env: &ExportEnv<'_>) {
        let Some(mut q) = self.quick.take() else {
            return;
        };
        let animated = Self::animated_track(env);
        let all = self.presets.clone();
        let mut presets: Vec<PresetInfo> = Vec::new();
        for p in all.iter().filter(|p| p.quick_export) {
            if p.family.is_none() || presets.iter().all(|k| k.family != p.family) {
                presets.push(p.clone());
            }
        }
        if q.selected.is_none() {
            q.selected = presets
                .iter()
                .find(|p| p.unavailable.is_none())
                .map(|p| p.name.clone());
        }
        let range = match env
            .project
            .map(|p| (p.marks(&p.open_sheet()).clone(), p.end(&p.open_sheet())))
        {
            Some((m, _)) if m.mark_in.is_some() && m.mark_out.is_some() => {
                let (a, b) = (m.mark_in.unwrap_or(0), m.mark_out.unwrap_or(0));
                format!(
                    "In–Out: {} – {} ({})",
                    env.project.map_or_else(String::new, |p| p.timecode(a)),
                    env.project.map_or_else(String::new, |p| p.timecode(b)),
                    env.project
                        .map_or_else(String::new, |p| p.length_timecode(b - a))
                )
            }
            Some((_, end)) => format!(
                "Whole timeline ({})",
                env.project
                    .map_or_else(String::new, |p| p.length_timecode(end))
            ),
            None => String::new(),
        };
        let mut open = true;
        let mut export = false;
        let mut cancel = false;
        crate::controls::dialog::window(ctx, "Quick Export", &mut open, |ui| {
            if presets.is_empty() {
                crate::controls::dialog::note(ui, "Loading presets…");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for p in &presets {
                    let shown = all
                        .iter()
                        .find(|m| {
                            p.family.is_some()
                                && m.family == p.family
                                && Some(&m.name) == q.selected.as_ref()
                        })
                        .unwrap_or(p);
                    let selected = q.selected.as_deref() == Some(shown.name.as_str());
                    let title = p.family.as_deref().unwrap_or(&p.title);
                    let text = match shown.unavailable {
                        Some(_) => format!("{title}\nNot available here"),
                        None => format!(
                            "{title}\n{} · {}",
                            shown.settings.container.extension().to_uppercase(),
                            size_of(shown)
                        ),
                    };
                    let r = ui
                        .add_enabled_ui(shown.unavailable.is_none(), |ui| {
                            ui.add_sized([150.0, 56.0], egui::Button::selectable(selected, text))
                        })
                        .inner;
                    if r.clicked() {
                        if !selected {
                            q.selected = Some(p.name.clone());
                        }
                        q.error = None;
                    }
                }
            });
            let picked = all.iter().find(|p| Some(&p.name) == q.selected.as_ref());
            if let Some(p) = picked {
                crate::controls::dialog::note(ui, p.description.clone());
            }
            crate::controls::dialog::form(ui, "quick-export-form", |ui| {
                if let Some(family) = picked.and_then(|p| p.family.as_ref()) {
                    crate::controls::dialog::row(ui, "Resolution", |ui| {
                        egui::ComboBox::from_id_salt("quick-export-resolution")
                            .selected_text(picked.map(size_of).unwrap_or_default())
                            .show_ui(ui, |ui| {
                                for m in all.iter().filter(|m| m.family.as_ref() == Some(family)) {
                                    let on = Some(&m.name) == q.selected.as_ref();
                                    if ui.selectable_label(on, size_of(m)).clicked() && !on {
                                        q.selected = Some(m.name.clone());
                                        q.error = None;
                                    }
                                }
                            });
                    });
                }
                crate::controls::dialog::row(ui, "Range", |ui| ui.label(&range));
                if let Some((_, name)) = &animated {
                    crate::controls::dialog::row(ui, "Subtitles", |ui| {
                        ui.label(format!("{name} burned in, words as spoken"))
                    });
                }
            });
            if let Some(e) = &q.error {
                crate::controls::dialog::warn(ui, e.clone());
            }
            let busy = self.starting.is_some();
            let usable = picked.is_some_and(|p| p.unavailable.is_none());
            crate::controls::dialog::footer(ui, |ui| {
                export = crate::controls::dialog::main_button(ui, "Export…", !busy && usable);
                cancel = ui.button("Cancel").clicked();
                match picked {
                    None => crate::controls::dialog::why(ui, "Pick a preset"),
                    Some(p) if p.unavailable.is_some() => crate::controls::dialog::why(
                        ui,
                        format!("{} isn't available here", p.title),
                    ),
                    _ => {}
                }
            });
        });
        if cancel {
            open = false;
        }
        if export && let Some(name) = q.selected.clone() {
            let ext = all
                .iter()
                .find(|p| p.name == name)
                .map_or("mp4", |p| p.settings.container.extension());
            let file = format!("{}.{ext}", Self::project_stem(env));
            let (dialogs, folder) = (env.pickers, env.exports_folder());
            let picking = Picked::ask(
                ctx,
                dialogs.save_file("Quick Export", &folder, &file, &[ext]),
            );
            q.error = None;
            let params = ExportParams {
                preset: Some(name),
                overwrite: true,
                background: true,
                subtitles_as: animated.as_ref().map(|_| SubtitlesAs::Burn),
                ..Default::default()
            };
            self.starting = Some(Starting {
                params,
                from: From::Quick,
                update: None,
                picking: Some(picking),
                ask: None,
                weights: false,
                offline: Vec::new(),
                check: None,
                existing: Vec::new(),
                rename: None,
            });
        }
        if open {
            self.quick = Some(q);
        }
    }

    fn starting(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        out: &mut ExportOut,
    ) {
        let Some(mut s) = self.starting.take() else {
            return;
        };
        if let Some(p) = &s.picking
            && let Some(choice) = p.take()
        {
            s.picking = None;
            match choice {
                None => return,
                Some(path) => {
                    out.remember_exports = Some(path.clone());
                    s.params.output = path;
                    self.send_start(sheet_id, ctx, live, env, &mut s);
                }
            }
        }
        if !s.offline.is_empty() {
            match ask_offline(ctx, &s.offline) {
                Some(true) => {
                    s.offline.clear();
                    self.send_checked(sheet_id, ctx, live, env, &mut s);
                }
                Some(false) => return,
                None => {}
            }
        }
        if let Some(check) = &s.check
            && let Some(r) = check.take()
        {
            s.check = None;
            match r {
                Ok(r) => {
                    s.existing = match &r.result {
                        vidcut_commands::Answer::Export(
                            vidcut_commands::ExportAnswer::RenderAdd(
                                vidcut_commands::RenderAddAnswer::Existing { existing },
                            )
                            | vidcut_commands::ExportAnswer::RenderUpdate(
                                vidcut_commands::RenderUpdateAnswer::Existing { existing },
                            ),
                        ) => existing
                            .iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect(),
                        _ => Vec::new(),
                    };
                    if s.existing.is_empty() {
                        self.send_now(sheet_id, ctx, live, env, &mut s);
                    }
                }
                Err(e) => {
                    if let Some(d) = &mut self.render {
                        d.error = Some(e.message);
                    }
                    return;
                }
            }
        }
        if !s.existing.is_empty() {
            self.starting = Some(s);
            return;
        }
        if let Some(p) = &s.rename
            && let Some(choice) = p.take()
        {
            s.rename = None;
            let Some(path) = choice else {
                return;
            };
            s.params.overwrite = path.exists();
            s.params.output = path.clone();
            if let Some(d) = &mut self.render {
                if let Some(stem) = path.file_stem() {
                    d.name = stem.to_string_lossy().to_string();
                }
                if let Some(folder) = path.parent() {
                    d.folder = folder.to_string_lossy().to_string();
                }
            }
            self.send_now(sheet_id, ctx, live, env, &mut s);
        }
        if s.weights {
            let (retimes, upscalers) = Self::ai_models(sheet_id, env);
            let needs = crate::controls::upscale::needed(&retimes, &upscalers);
            let answer = if needs.is_empty() {
                Some(false)
            } else {
                crate::controls::ask::ask_download(ctx, "export-download", &needs, "Download")
            };
            if let Some(download) = answer {
                s.weights = false;
                if download {
                    s.params.download = true;
                }
                s.ask = Some(Ask::send_request(live, ctx, s.request()));
            }
        }
        if let Some(ask) = &s.ask
            && let Some(r) = ask.take()
        {
            match r {
                Ok(r) => match s.from {
                    From::Quick => self.quick = None,
                    From::Page => {
                        if let vidcut_commands::Answer::Export(
                            vidcut_commands::ExportAnswer::RenderAdd(
                                vidcut_commands::RenderAddAnswer::Added { id },
                            ),
                        ) = &r.result
                        {
                            self.selected = vec![*id];
                        }
                        if let Some(d) = &mut self.render {
                            d.output_tab = 0;
                        }
                        self.editing = None;
                        if let Some(job) = s.update.and_then(|u| u.next)
                            && let Err(e) = self.edit_job(job, env, out)
                            && let Some(d) = &mut self.render
                        {
                            d.error = Some(e);
                        }
                    }
                },
                Err(e) => match s.from {
                    From::Quick => {
                        if let Some(q) = &mut self.quick {
                            q.error = Some(e.message);
                        }
                    }
                    From::Page => {
                        if let Some(d) = &mut self.render {
                            d.error = Some(e.message);
                        }
                    }
                },
            }
            return;
        }
        self.starting = Some(s);
    }

    fn ai_models(sheet_id: &SheetId, env: &ExportEnv<'_>) -> bridge::Models {
        env.project
            .map(|p| bridge::ask().models_used(p, sheet_id))
            .unwrap_or_default()
    }

    fn send_start(
        &self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        s: &mut Starting,
    ) {
        s.offline = env.project.map_or_else(Vec::new, |p| {
            let clips = (p.tracks(sheet_id).iter().flat_map(TrackView::playing)).map(|c| c.clip);
            p.offline_in(clips).iter().map(|m| m.name.clone()).collect()
        });
        if s.offline.is_empty() {
            self.send_checked(sheet_id, ctx, live, env, s);
        }
    }

    fn send_checked(
        &self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        s: &mut Starting,
    ) {
        if s.from == From::Page && !s.params.overwrite {
            s.check = Some(Ask::send_request_dry(live, ctx, s.request()));
            return;
        }
        self.send_now(sheet_id, ctx, live, env, s);
    }

    fn send_now(
        &self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        s: &mut Starting,
    ) {
        let (retimes, upscalers) = Self::ai_models(sheet_id, env);
        if !crate::controls::upscale::needed(&retimes, &upscalers).is_empty() {
            s.weights = true;
        } else {
            s.ask = Some(Ask::send_request(live, ctx, s.request()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_render(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        d: &mut Render,
        update: Option<Update>,
        out: &mut ExportOut,
    ) {
        let sub = (!d.per_clip && !d.subfolder.trim().is_empty()).then_some(d.subfolder.trim());
        if vidcut_project::export::written_twice_in(&d.output(), sub, &d.more).is_some() {
            self.duplicate_paths = true;
            return;
        }
        let params = match d.try_params() {
            Ok(p) => p,
            Err(e) => {
                d.error = Some(e);
                return;
            }
        };
        d.error = None;
        out.remember_exports = Some(d.output());
        let mut s = Starting {
            ask: None,
            params,
            from: From::Page,
            update,
            picking: None,
            weights: false,
            offline: Vec::new(),
            check: None,
            existing: Vec::new(),
            rename: None,
        };
        self.send_start(sheet_id, ctx, live, env, &mut s);
        self.starting = Some(s);
    }

    pub(super) fn refresh_plan(
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        d: &mut Render,
    ) {
        if let Some(ask) = &d.plan
            && let Some(r) = ask.take()
        {
            d.plan = None;
            d.plan_result = Some(match r {
                Ok(r) => match r.result {
                    vidcut_commands::Answer::Export(ExportAnswer::Plan(p)) => Ok(*p),
                    _ => Err("unexpected plan response".to_string()),
                },
                Err(e) => Err(e.message),
            });
        }
        if d.plan.is_some() {
            return;
        }
        let params = d.try_params();
        let rev = env.project.map_or(0, |p| p.rev);
        if d.planned.as_ref() == Some(&(params.clone(), rev)) {
            return;
        }
        let Ok(export_params) = params else {
            let err = params.unwrap_err();
            d.planned = Some((Err(err.clone()), rev));
            d.plan_result = Some(Err(err));
            return;
        };
        let local = if d.folder.trim().is_empty() {
            Err("Choose a location".to_string())
        } else if !d.per_clip && !d.timeline_name && d.name.trim().is_empty() {
            Err("Name the file".to_string())
        } else if let Some(why) = bridge::ask()
            .more_refused(d.per_clip, &d.settings)
            .filter(|_| !d.more.is_empty())
        {
            Err(more_refused(why).to_string())
        } else {
            validate(&d.settings).map_err(|e| e.message)
        };
        d.planned = Some((Ok(export_params.clone()), rev));
        match local {
            Err(e) => d.plan_result = Some(Err(e)),
            Ok(()) => {
                d.plan_result = None;
                d.plan = Some(Ask::send_request(
                    live,
                    ctx,
                    Request::Export(ExportCommand::ExportPlan(export_params)),
                ));
            }
        }
    }

    pub(super) fn plan_fresh(d: &Render, env: &ExportEnv<'_>) -> bool {
        d.plan.is_none()
            && d.planned.as_ref() == Some(&(d.try_params(), env.project.map_or(0, |p| p.rev)))
    }

    pub(super) fn plan_ready(&self, d: &Render, env: &ExportEnv<'_>) -> bool {
        Self::plan_fresh(d, env) && matches!(d.plan_result, Some(Ok(_))) && self.starting.is_none()
    }

    pub(super) fn save_preset_form(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        d: &mut Render,
    ) {
        let Some(mut s) = d.save.take() else {
            return;
        };
        let mut keep = true;
        if let Some(ask) = &s.ask
            && let Some(r) = ask.take()
        {
            s.ask = None;
            match r {
                Ok(r) => {
                    if let vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::PresetsSave(a),
                    ) = &r.result
                    {
                        d.preset = a.preset.name.clone();
                        d.base = d.settings.clone();
                    }
                    self.refresh_presets(ctx, live);
                    keep = false;
                }
                Err(e) => s.error = Some(e.message),
            }
        }
        ui.group(|ui| {
            ui.label(RichText::new("Save As New Preset").strong());
            crate::controls::dialog::form(ui, "save-preset-form", |ui| {
                crate::controls::dialog::row(ui, "Name", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut s.name)
                            .hint_text("my-web-preset")
                            .desired_width(160.0),
                    )
                });
                crate::controls::dialog::row(ui, "Title", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut s.title)
                            .hint_text("My Web Preset")
                            .desired_width(160.0),
                    )
                });
            });
            ui.checkbox(&mut s.quick_export, "Add to Quick Export");
            ui.checkbox(&mut s.overwrite, "Replace a preset of that name");
            if let Some(e) = &s.error {
                ui.label(RichText::new(e).color(theme::colors().error));
            }
            ui.horizontal(|ui| {
                let ok = !s.name.trim().is_empty() && s.ask.is_none();
                if ui
                    .add_enabled(ok, egui::Button::new("Save Preset"))
                    .clicked()
                {
                    let settings = d.settings.clone();
                    let title = s.title.trim();
                    let mut save = PresetsSave::new(s.name.trim());
                    save.title = Some(if title.is_empty() {
                        s.name.trim().to_string()
                    } else {
                        title.to_string()
                    });
                    save.quick_export = s.quick_export;
                    save.settings = Some(settings);
                    save.overwrite = s.overwrite;
                    s.error = None;
                    s.ask = Some(Ask::send_request(
                        live,
                        ctx,
                        Request::Project(ProjectCommand::PresetsSave(save)),
                    ));
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
                if s.name.trim().is_empty() {
                    crate::controls::dialog::why(ui, "Name it first");
                }
            });
        });
        if keep {
            d.save = Some(s);
        }
    }

    pub(super) fn preset_transfer(
        &mut self,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        d: &mut Render,
        size: (u32, u32),
        out: &mut ExportOut,
    ) {
        let Some(state) = d.preset_io.take() else {
            return;
        };
        d.preset_io = match state {
            PresetTransfer::PickImport(p) => match p.take() {
                None => Some(PresetTransfer::PickImport(p)),
                Some(None) => None,
                Some(Some(path)) => Some(PresetTransfer::Importing {
                    ask: Ask::send_request(
                        live,
                        ctx,
                        Request::Project(ProjectCommand::PresetsImport {
                            path: path.clone(),
                            name: None,
                            overwrite: false,
                        }),
                    ),
                    path,
                }),
            },
            PresetTransfer::Importing { ask, path } => match ask.take() {
                None => Some(PresetTransfer::Importing { ask, path }),
                Some(Ok(r)) => {
                    if let vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::PresetsImport(a),
                    ) = &r.result
                    {
                        out.say = Some(format!("Imported preset {}", a.preset.title));
                        let settings = a.preset.settings_for(size);
                        d.use_preset(&PresetInfo {
                            name: a.preset.name.clone(),
                            title: a.preset.title.clone(),
                            description: a.preset.description.clone(),
                            quick_export: a.preset.quick_export,
                            family: a.preset.family.clone(),
                            turns: a.preset.turns,
                            user: true,
                            settings,
                            unavailable: None,
                        });
                        d.error = None;
                    }
                    self.refresh_presets(ctx, live);
                    None
                }
                Some(Err(e)) if e.code == vidcut_base::ErrorCode::InvalidEdit => {
                    Some(PresetTransfer::ConfirmOverwrite {
                        path,
                        message: e.message,
                    })
                }
                Some(Err(e)) => {
                    d.error = Some(e.message);
                    None
                }
            },
            PresetTransfer::ConfirmOverwrite { path, message } => {
                Some(PresetTransfer::ConfirmOverwrite { path, message })
            }
            PresetTransfer::PickExport(p, name) => match p.take() {
                None => Some(PresetTransfer::PickExport(p, name)),
                Some(None) => None,
                Some(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("toml");
                    }
                    Some(PresetTransfer::Exporting(Ask::send_request(
                        live,
                        ctx,
                        Request::Project(ProjectCommand::PresetsExport {
                            name,
                            path,
                            overwrite: true,
                        }),
                    )))
                }
            },
            PresetTransfer::Exporting(ask) => match ask.take() {
                None => Some(PresetTransfer::Exporting(ask)),
                Some(Ok(r)) => {
                    let path = match &r.result {
                        vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::PresetsExport(a),
                        ) => a.path.to_string_lossy().into_owned(),
                        _ => String::new(),
                    };
                    out.say = Some(format!("Exported preset to {path}"));
                    d.error = None;
                    None
                }
                Some(Err(e)) => {
                    d.error = Some(e.message);
                    None
                }
            },
            PresetTransfer::Updating(ask) => match ask.take() {
                None => Some(PresetTransfer::Updating(ask)),
                Some(Ok(_)) => {
                    d.base = d.settings.clone();
                    d.error = None;
                    out.say = Some(format!("Updated preset {}", d.preset));
                    self.refresh_presets(ctx, live);
                    None
                }
                Some(Err(e)) => {
                    d.error = Some(e.message);
                    None
                }
            },
        };
    }

    pub(crate) fn watch_jobs(&mut self, now: f64, env: &ExportEnv<'_>) {
        let mut changed = false;
        let mut failed = false;
        for j in env.jobs.iter() {
            let was = self.jobs_seen.insert(j.id, j.state);
            if was != Some(j.state) && (was.is_none() || !j.unfinished()) {
                changed = true;
                failed |= j.state == JobState::Failed;
                if was.is_some_and(|w| {
                    matches!(w, JobState::Queued | JobState::Running | JobState::Paused)
                }) && j.state == JobState::Done
                    && Self::own_render_job(j, env)
                    && self.review_before_upload
                {
                    let id = j.render.expect("a render queue job");
                    if !self.pending_review.iter().any(|r| r.job == id) {
                        let outputs = j
                            .outputs
                            .iter()
                            .flat_map(|o| {
                                std::iter::once(o.path.clone()).chain(o.more.iter().cloned())
                            })
                            .collect();
                        self.pending_review.push(ReviewJob {
                            job: id,
                            title: j.title.clone(),
                            outputs,
                        });
                    }
                }
            }
        }
        let jobs = env.jobs;
        self.jobs_seen
            .retain(|id, _| jobs.iter().any(|j| &j.id == id));
        if changed {
            self.jobs_glow_until = now + JOBS_GLOW;
        }
        if failed && !self.show_jobs {
            self.jobs_failed_unseen = true;
        }
    }

    pub(crate) fn jobs_button(&mut self, ui: &mut egui::Ui, jobs: &[JobInfo]) -> egui::Response {
        let now = ui.input(|i| i.time);
        let running = jobs.iter().filter(|j| j.unfinished()).count();
        let label = match running {
            0 => "Jobs".to_string(),
            n => format!("Jobs ({n})"),
        };
        let label = match self.jobs_failed_unseen {
            true => RichText::new(label).color(theme::colors().error),
            false => RichText::new(label),
        };
        let button = ui.toggle_value(&mut self.show_jobs, label);
        let left = self.jobs_glow_until - now;
        if left > 0.0 {
            ui.painter().rect_stroke(
                button.rect.expand(2.0),
                egui::CornerRadius::same(4),
                egui::Stroke::new(
                    2.0,
                    theme::colors()
                        .accent
                        .gamma_multiply((left / JOBS_GLOW) as f32),
                ),
                egui::StrokeKind::Outside,
            );
            crate::controls::video::repaint_in(ui.ctx(), std::time::Duration::from_millis(33));
        }
        button
    }

    pub(crate) fn show_jobs(&self) -> bool {
        self.show_jobs
    }

    pub(crate) fn set_show_jobs(&mut self, open: bool) {
        self.show_jobs = open;
    }

    pub(crate) fn jobs_body(
        &mut self,
        ui: &mut egui::Ui,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
    ) -> ExportOut {
        let mut out = ExportOut::default();
        self.jobs_failed_unseen = false;
        let jobs = env.jobs;
        let rate = env.project.map(|p| p.fps().as_f64());
        let project = env.project_path.map(Path::to_path_buf);
        if jobs.is_empty() {
            ui.label(dim("No jobs yet. Jobs from the CLI show here too."));
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for j in jobs.iter().rev() {
                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&j.title).strong());
                        match j.origin {
                            "ipc" => ui.label(dim("script")),
                            "session" => ui.label(dim("automatic")),
                            _ => ui.label(""),
                        };
                    });
                    job_chips(ui, j);
                    for w in job_warnings(j) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("⚠ {w}")).color(ui.visuals().warn_fg_color),
                            )
                            .wrap(),
                        );
                    }
                    for n in job_notes(j) {
                        ui.add(egui::Label::new(dim(n)).wrap());
                    }
                    let can_rewind = Self::can_rewind_job(j, env);
                    let mut job_send = Vec::new();
                    job_view(ui, j, can_rewind, live, |request| {
                        job_send.push(request);
                    });
                    out.send.extend(job_send);
                    egui::CollapsingHeader::new("Details")
                        .id_salt(("job-details", &j.id))
                        .show(ui, |ui| job_details(ui, j, rate, project.as_deref()));
                });
            }
        });
        out
    }

    pub(crate) fn import_timeline(
        &mut self,
        ctx: &egui::Context,
        flatten: bool,
        env: &ExportEnv<'_>,
    ) {
        self.flatten = flatten;
        let (dialogs, folder) = (env.pickers, env.exports_folder());
        self.otio = Some(Otio::PickImport(Picked::ask(
            ctx,
            dialogs.pick_file("Import Timeline", &folder, &["otio", "otioz"]),
        )));
    }

    pub(crate) fn export_timeline(
        &mut self,
        ctx: &egui::Context,
        bundle: bool,
        env: &ExportEnv<'_>,
    ) {
        let (dialogs, folder) = (env.pickers, env.exports_folder());
        let ext = if bundle { "otioz" } else { "otio" };
        let stem = if let Some(c) = env.project.and_then(|p| p.open_compound()) {
            c.name.replace(['/', '\\'], "-")
        } else {
            match env.project.and_then(|p| p.timeline()) {
                Some(t) => t.name.replace(['/', '\\'], "-"),
                None => Self::project_stem(env),
            }
        };
        let file = format!("{stem}.{ext}");
        let title = if bundle {
            "Export Timeline with Media"
        } else {
            "Export Timeline"
        };
        self.otio = Some(Otio::PickExport(
            Picked::ask(ctx, dialogs.save_file(title, &folder, &file, &[ext])),
            ext,
        ));
    }

    fn otio_windows(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        env: &ExportEnv<'_>,
        out: &mut ExportOut,
    ) {
        if let Some((name, warnings)) = self.warnings.clone() {
            let mut open = true;
            let mut close = false;
            crate::controls::dialog::window(ctx, "Imported With Warnings", &mut open, |ui| {
                ui.label(format!("{name} was imported, except:"));
                for w in &warnings {
                    crate::controls::dialog::warn(ui, w.clone());
                }
                crate::controls::dialog::footer(ui, |ui| {
                    close = crate::controls::dialog::main_button(ui, "Close", true);
                });
            });
            if !open || close {
                self.warnings = None;
            }
        }
        let Some(state) = self.otio.take() else {
            return;
        };
        let import = |this: &mut Self,
                      out: &mut ExportOut,
                      path: PathBuf,
                      mode: ImportMode,
                      search: Option<PathBuf>| {
            if vidcut_project::lookup::timelines::is_otioz(&path) {
                out.say = Some(format!(
                    "Unpacking the media of {}…",
                    path.file_name()
                        .map_or(String::new(), |n| n.to_string_lossy().into_owned())
                ));
            }
            let mut params = TimelineImport {
                path: Some(path.clone()),
                mode,
                search: search.into_iter().collect(),
                flatten: this.flatten,
                ..Default::default()
            };
            if mode == ImportMode::New {
                params.name = Some(this.import_name.trim().to_string());
                params.bin = Some(env.pool_bin.to_string());
            }
            Otio::Importing {
                ask: Ask::send_request(
                    live,
                    ctx,
                    Request::Timeline(TimelineCommand::TimelineImport(params)),
                ),
                path,
                mode,
            }
        };
        self.otio = match state {
            Otio::PickImport(p) => match p.take() {
                None => Some(Otio::PickImport(p)),
                Some(None) => None,
                Some(Some(path)) => {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
                    Some(Otio::Choose(path, stem.unwrap_or_default()))
                }
            },
            Otio::Choose(path, mut name) => {
                let empty = env.project.is_none_or(|p| !p.tracks(sheet_id).has_clips());
                let flatten = self.flatten;
                let mut choice = None;
                let modal =
                    egui::Modal::new(egui::Id::unique("otio-import-choice")).show(ctx, |ui| {
                        ui.label(format!(
                            "Import {}:",
                            path.file_name()
                                .map_or(String::new(), |n| n.to_string_lossy().into_owned())
                        ));
                        ui.horizontal(|ui| {
                            ui.label("Timeline Name");
                            ui.text_edit_singleline(&mut name);
                        });
                        ui.horizontal(|ui| {
                            let named = !name.trim().is_empty();
                            if ui
                                .add_enabled(named, egui::Button::new("New Timeline"))
                                .clicked()
                            {
                                choice = Some(Some(ImportMode::New));
                            }
                            if ui.button("Append to the Timeline").clicked() {
                                choice = Some(Some(ImportMode::Append));
                            }
                            if !empty && ui.button("Replace the Timeline").clicked() {
                                choice = Some(Some(ImportMode::Replace));
                            }
                            if !flatten && ui.button("As a Compound Clip").clicked() {
                                choice = Some(Some(ImportMode::Compound));
                            }
                            if ui.button("Media Only").clicked() {
                                choice = Some(Some(ImportMode::Media));
                            }
                            if ui.button("Cancel").clicked() {
                                choice = Some(None);
                            }
                        });
                    });
                if choice.is_none() && escape_cancels(ctx, &modal) {
                    choice = Some(None);
                }
                match choice {
                    None => Some(Otio::Choose(path, name)),
                    Some(None) => None,
                    Some(Some(mode)) => {
                        self.import_name = name;
                        Some(import(self, out, path, mode, None))
                    }
                }
            }
            Otio::Missing {
                path,
                mode,
                message,
            } => {
                let mut choice = None;
                let modal =
                    egui::Modal::new(egui::Id::unique("otio-missing-media")).show(ctx, |ui| {
                        ui.set_max_width(520.0);
                        ui.label(&message);
                        ui.label(dim("Choose a folder to look in (subfolders too)."));
                        ui.horizontal(|ui| {
                            if ui.button("Choose Folder…").clicked() {
                                choice = Some(true);
                            }
                            if ui.button("Cancel").clicked() {
                                choice = Some(false);
                            }
                        });
                    });
                if choice.is_none() && escape_cancels(ctx, &modal) {
                    choice = Some(false);
                }
                match choice {
                    None => Some(Otio::Missing {
                        path,
                        mode,
                        message,
                    }),
                    Some(false) => None,
                    Some(true) => {
                        let (dialogs, folder) = (env.pickers, env.exports_folder());
                        Some(Otio::PickSearch {
                            picked: Picked::ask(
                                ctx,
                                dialogs.pick_folder("Where Is the Media?", &folder),
                            ),
                            path,
                            mode,
                        })
                    }
                }
            }
            Otio::PickSearch { picked, path, mode } => match picked.take() {
                None => Some(Otio::PickSearch { picked, path, mode }),
                Some(None) => None,
                Some(Some(dir)) => Some(import(self, out, path, mode, Some(dir))),
            },
            Otio::Importing { ask, path, mode } => match ask.take() {
                None => Some(Otio::Importing { ask, path, mode }),
                Some(Ok(r)) => {
                    let (name, clips, media, warnings) = match &r.result {
                        vidcut_commands::Answer::Timeline(
                            vidcut_commands::TimelineAnswer::Import(imported),
                        ) => (
                            imported.name.clone(),
                            imported.clips.len(),
                            imported.media.len(),
                            imported.warnings.clone(),
                        ),
                        _ => ("the timeline".to_string(), 0, 0, Vec::new()),
                    };
                    out.say = Some(match mode {
                        ImportMode::Compound => format!("Imported {name} as a compound clip"),
                        ImportMode::Media => {
                            format!("Imported {media} media file(s) from {name}")
                        }
                        _ => format!("Imported {clips} clip(s) from {name}"),
                    });
                    if !warnings.is_empty() {
                        self.warnings = Some((name, warnings));
                    }
                    None
                }
                Some(Err(e)) if e.code == vidcut_base::ErrorCode::Media => Some(Otio::Missing {
                    path,
                    mode,
                    message: e.message,
                }),
                Some(Err(e)) => {
                    out.say = Some(format!("Import failed: {}", e.message));
                    None
                }
            },
            Otio::PickExport(p, ext) => match p.take() {
                None => Some(Otio::PickExport(p, ext)),
                Some(None) => None,
                Some(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension(ext);
                    }
                    out.remember_exports = Some(path.clone());
                    let background = !vidcut_project::export::is_otio(&path);
                    let mut params = ExportParams::new(path);
                    params.overwrite = true;
                    params.background = background;
                    Some(Otio::Exporting(Ask::send_request(
                        live,
                        ctx,
                        Request::Export(ExportCommand::ExportStart(params)),
                    )))
                }
            },
            Otio::Exporting(ask) => match ask.take() {
                None => Some(Otio::Exporting(ask)),
                Some(Ok(r)) => {
                    if let vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::Start(
                        start,
                    )) = &r.result
                    {
                        match start.as_ref() {
                            vidcut_commands::ExportStartAnswer::Job(j) => {
                                out.say = Some(format!("Writing {} ({})", j.title, j.id));
                            }
                            vidcut_commands::ExportStartAnswer::Queued { job, .. } => {
                                out.say = Some(format!("Writing the bundle ({job})"));
                            }
                            vidcut_commands::ExportStartAnswer::Timeline(t) => {
                                if let Some(o) = t.outputs.first() {
                                    out.say = Some(format!(
                                        "Wrote {} ({} clips)",
                                        o.path.display(),
                                        o.clips
                                    ));
                                }
                            }
                            vidcut_commands::ExportStartAnswer::Media(_) => {}
                        }
                    }
                    None
                }
                Some(Err(e)) => {
                    out.say = Some(format!("Export failed: {}", e.message));
                    None
                }
            },
        };
    }

    fn quit_window(&mut self, ctx: &egui::Context, env: &ExportEnv<'_>) {
        let running = env.jobs.iter().filter(|j| j.unfinished()).count();
        if ctx.input(|i| i.viewport().close_requested()) && running > 0 && !self.quit_confirmed {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
        if !self.confirm_quit {
            return;
        }
        if running == 0 {
            self.confirm_quit = false;
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("quit-while-exporting")).show(ctx, |ui| {
            ui.label(format!(
                "{running} job(s) still running. Quitting cancels them."
            ));
            ui.horizontal(|ui| {
                if ui.button("Keep Running").clicked() {
                    self.confirm_quit = false;
                }
                if ui.button("Cancel Jobs and Quit").clicked() {
                    self.confirm_quit = false;
                    self.quit_confirmed = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if self.confirm_quit && escape_cancels(ctx, &modal) {
            self.confirm_quit = false;
        }
    }
}

fn ask_offline(ctx: &egui::Context, names: &[String]) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("export-offline")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Media Offline");
        ui.add(egui::Label::new(names.join(", ")).wrap());
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Export Anyway", true) {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}

const SWEEP_LEG: f64 = 1.0;

fn sweep(time: f64) -> (f32, bool) {
    let phase = (time / SWEEP_LEG).rem_euclid(2.0);
    let forward = phase < 1.0;
    let t = if forward { phase } else { 2.0 - phase };
    let t = t * t * (3.0 - 2.0 * t);
    (t as f32, forward)
}

fn job_meter(j: &JobInfo) -> (Option<f32>, String) {
    if j.measuring {
        return (
            Some(j.progress.clamp(0.0, 1.0) as f32),
            format!(
                "measuring light for the HDR metadata · {:.0}%",
                j.progress * 100.0
            ),
        );
    }
    match j.fraction() {
        None => (
            None,
            if j.state == JobState::Paused {
                format!("Paused · {} elapsed", clock(j.active_elapsed()))
            } else {
                format!("{} elapsed", clock(j.active_elapsed()))
            },
        ),
        Some(share) => {
            let text = match j.eta {
                Some(eta) => format!(
                    "{:.0}% · {} elapsed · about {} left",
                    share * 100.0,
                    clock(j.elapsed),
                    clock(eta)
                ),
                None if j.state == JobState::Paused => {
                    format!(
                        "{:.0}% · {} elapsed · paused",
                        share * 100.0,
                        clock(j.elapsed)
                    )
                }
                None => "starting…".into(),
            };
            (Some(share as f32), text)
        }
    }
}

fn fade(color: egui::Color32, alpha: f32) -> egui::Color32 {
    let [r, g, b, a] = color.to_array();
    egui::Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * alpha) as u8)
}

fn sweep_span(width: f32, height: f32) -> f32 {
    let lo = height * 2.0;
    let hi = width;
    if lo <= hi {
        (width * 0.36).clamp(lo, hi)
    } else {
        hi
    }
}

fn paint_sweep(painter: &egui::Painter, bar: egui::Rect, color: egui::Color32, time: f64) {
    let span = sweep_span(bar.width(), bar.height());
    let (t, forward) = sweep(time);
    let x = bar.left() + (bar.width() - span) * t;
    let body = egui::Rect::from_min_size(egui::pos2(x, bar.top()), egui::vec2(span, bar.height()));
    let radius = bar.height() * 0.5;
    let steps = 24;
    for i in 0..steps {
        let toward_head = i as f32 / (steps - 1) as f32;
        let cover = 1.0 - toward_head;
        let w = bar.height() + (span - bar.height()) * cover;
        let left = if forward {
            body.right() - w
        } else {
            body.left()
        };
        let rect =
            egui::Rect::from_min_size(egui::pos2(left, body.top()), egui::vec2(w, body.height()));
        painter.rect_filled(rect, radius, fade(color, 0.22 + 0.78 * toward_head));
    }
}

fn job_bar(ui: &mut egui::Ui, share: Option<f32>, text: &str) {
    if let Some(share) = share {
        ui.add(
            egui::ProgressBar::new(share)
                .text(text)
                .desired_width(360.0),
        );
        return;
    }
    let height = ui.spacing().interact_size.y;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(360.0, height), egui::Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, ui.is_enabled(), text)
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let track = ui.visuals().extreme_bg_color;
    let fill = ui.visuals().selection.bg_fill;
    let text_color = ui.visuals().text_color();
    let painter = ui.painter();
    painter.rect_filled(rect, height * 0.5, track);
    paint_sweep(painter, rect, fill, ui.input(|i| i.time));
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let pos = rect.left_center() - egui::vec2(0.0, galley.size().y * 0.5)
        + egui::vec2(ui.spacing().item_spacing.x, 0.0);
    painter.with_clip_rect(rect).galley(pos, galley, text_color);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiskCheck {
    Ok,
    Low { needed: u64, free: u64 },
}

pub(crate) fn preflight_disk(estimated: u64, free: u64, faststart_mp4_mov: bool) -> DiskCheck {
    let max_faststart = if faststart_mp4_mov { estimated } else { 0 };
    preflight_queue_disk(estimated, max_faststart, free)
}

pub(crate) fn preflight_queue_disk(raw_sum: u64, max_faststart: u64, free: u64) -> DiskCheck {
    if raw_sum == 0 {
        return DiskCheck::Ok;
    }
    let with_headroom = ((raw_sum as f64) * 1.15).ceil() as u64;
    let needed = raw_sum.saturating_add(max_faststart).max(with_headroom);
    match needed > free {
        true => DiskCheck::Low { needed, free },
        false => DiskCheck::Ok,
    }
}

fn bitrate_from_bpp(width: u32, height: u32, fps: f64, bpp: f64) -> u64 {
    let pixels = f64::from(width.max(1)) * f64::from(height.max(1));
    let rate = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        24.0
    };
    let bpp = if bpp.is_finite() && bpp > 0.0 {
        bpp
    } else {
        0.0
    };
    (pixels * rate * bpp).round().clamp(0.0, u64::MAX as f64) as u64
}

fn bpp_from_bitrate(width: u32, height: u32, fps: f64, bitrate: u64) -> f64 {
    let pixels = f64::from(width.max(1)) * f64::from(height.max(1));
    let rate = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        24.0
    };
    bitrate as f64 / (pixels * rate)
}

pub(crate) fn job_view(
    ui: &mut egui::Ui,
    j: &JobInfo,
    can_rewind: bool,
    live: &bridge::Bridge,
    mut send: impl FnMut(Request),
) {
    match j.state {
        JobState::Queued => {
            ui.label(dim("Waiting for the jobs before it"));
            if ui.button("Cancel").clicked() {
                send(Request::Export(ExportCommand::JobsCancel { job: j.id }));
            }
        }
        JobState::Running => {
            let (share, text) = job_meter(j);
            job_bar(ui, share, &text);
            use vidcut_project::export::notes::Stage;
            let (done, total) = (j.frames, j.total);
            ui.label(dim(match j.stage {
                Some(Stage::Downloading) => format!(
                    "downloading {} · {:.0} / {:.0} MB",
                    j.details.downloading.as_deref().unwrap_or("files"),
                    done as f64 / 1e6,
                    total as f64 / 1e6
                ),
                Some(Stage::Listening) => {
                    format!("listening · {} / {} s of sound", done / 1000, total / 1000)
                }
                Some(Stage::Loading) => "loading the model".into(),
                Some(Stage::Speakers) => {
                    format!("finding the speakers in {} s of sound", total / 1000)
                }
                Some(Stage::Uploading) => format!(
                    "uploading · {:.0} / {:.0} MB",
                    done as f64 / 1e6,
                    total as f64 / 1e6
                ),
                Some(Stage::Waiting) => "waiting for the reply".into(),
                Some(Stage::Transcribing) => {
                    format!(
                        "transcribing · {} / {} s of speech",
                        done / 1000,
                        total / 1000
                    )
                }
                None if matches!(
                    j.kind,
                    JobKind::Subtitles | JobKind::Words | JobKind::Transcript
                ) =>
                {
                    "preparing…".into()
                }
                None => format!(
                    "{done} / {total} frames{}{}",
                    if j.outputs.len() > 1 {
                        format!(" · file {} of {}", j.output + 1, j.outputs.len())
                    } else {
                        String::new()
                    },
                    if j.passes > 1 {
                        format!(" · pass {} of {}", j.pass, j.passes)
                    } else {
                        String::new()
                    }
                ),
            }));
            ui.horizontal(|ui| {
                if j.kind == JobKind::Export {
                    if ui.button("Pause").clicked() {
                        send(Request::Export(ExportCommand::JobsPause { job: j.id }));
                    }
                    if ui
                        .add_enabled(can_rewind, egui::Button::new("Rewind"))
                        .clicked()
                    {
                        send(Request::Export(ExportCommand::JobsRewind {
                            job: j.id,
                            to: TimeSpec::Keyword(Keyword::Playhead),
                        }));
                    }
                }
                if ui.button("Cancel").clicked() {
                    send(Request::Export(ExportCommand::JobsCancel { job: j.id }));
                }
            });
        }
        JobState::Paused => {
            let (share, text) = job_meter(j);
            job_bar(ui, share, &text);
            ui.label(
                RichText::new(format!("Paused · {} / {} frames", j.frames, j.total))
                    .color(ui.visuals().warn_fg_color),
            );
            ui.horizontal(|ui| {
                if ui.button("Resume").clicked() {
                    send(Request::Export(ExportCommand::JobsResume { job: j.id }));
                }
                if ui
                    .add_enabled(can_rewind, egui::Button::new("Rewind"))
                    .clicked()
                {
                    send(Request::Export(ExportCommand::JobsRewind {
                        job: j.id,
                        to: TimeSpec::Keyword(Keyword::Playhead),
                    }));
                }
                if ui.button("Cancel").clicked() {
                    send(Request::Export(ExportCommand::JobsCancel { job: j.id }));
                }
            });
        }
        JobState::Done => {
            ui.label(
                RichText::new(format!("Done in {}", clock(j.elapsed))).color(theme::colors().ok),
            );
            ui.horizontal(|ui| {
                if let Some(path) = job_paths(j) {
                    ui.label(dim(path.display().to_string()));
                    if ui.small_button("Open").clicked() {
                        live.open_file(path.to_path_buf());
                    }
                    if ui.small_button("Show in Folder").clicked() {
                        live.reveal_file(path.to_path_buf());
                    }
                }
            });
        }
        JobState::Cancelled => {
            ui.label(dim(if j.kind == JobKind::Proxy {
                "Cancelled; no proxy was recorded"
            } else {
                "Cancelled; nothing was written"
            }));
            run_again(ui, j, &mut send);
        }
        JobState::Failed => {
            let e = j.error.as_ref().map_or("", |e| e.message.as_str());
            ui.label(RichText::new(format!("Failed: {e}")).color(theme::colors().error));
            run_again(ui, j, &mut send);
        }
    }
}

fn run_again(ui: &mut egui::Ui, j: &JobInfo, send: &mut impl FnMut(Request)) {
    if job_method(j).is_some() && ui.small_button("Run Again").clicked() {
        send((*j.params).clone());
    }
}

const JOBS_GLOW: f64 = 1.5;

fn job_chips(ui: &mut egui::Ui, j: &JobInfo) {
    let d = &j.details;
    let mut chips = Vec::new();
    if let Some(v) = &d.video {
        chips.push(format!("{} · {}-bit", v.encoder, v.bits));
        if v.passes > 1 {
            chips.push(format!("{} passes", v.passes));
        }
        if v.gpu_frames_in {
            chips.push("frames on the GPU".into());
        }
    }
    if let Some(decode) = decoded_on(&d.sources) {
        chips.push(decode.into());
    }
    if !d.tried.is_empty() {
        chips.push(match d.tried.len() {
            1 => "1 encoder failed".into(),
            n => format!("{n} encoders failed"),
        });
    }
    if let Some(n) = speech_of(j) {
        chips.push(n.model.clone());
        if let Some(l) = &n.language {
            chips.push(crate::controls::text::language_label(l));
        }
        if let Some(by) = n.speakers_by.as_deref().filter(|b| *b != "auto") {
            chips.push(format!("speakers by {}", speakers_name(by)));
        }
        if let Some(device) = &n.device {
            chips.push(format!("on {device}"));
        }
    }
    if chips.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let row = ui.max_rect().width();
        for c in chips {
            chip(ui, c, row);
        }
    });
}

fn chip(ui: &mut egui::Ui, text: String, row: f32) {
    let margin = egui::vec2(6.0, 1.0);
    let galley = egui::WidgetText::from(RichText::new(text).small()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        row - 2.0 * margin.x,
        egui::TextStyle::Small,
    );
    let (rect, _) = ui.allocate_exact_size(galley.size() + 2.0 * margin, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        ui.visuals().faint_bg_color,
    );
    painter.galley(rect.min + margin, galley, ui.visuals().text_color());
}

fn job_details(ui: &mut egui::Ui, j: &JobInfo, rate: Option<f64>, project: Option<&Path>) {
    ui.horizontal(|ui| {
        if ui.small_button("Copy Details").clicked() {
            ui.ctx().copy_text(details_text(j, rate));
        }
        if job_method(j).is_some() && ui.small_button("Copy as Command").clicked() {
            let mut req = j.params.clone();
            if let Request::Export(ExportCommand::ExportStart(p)) = &mut *req {
                p.background = false;
            }
            ui.ctx().copy_text(bridge::ask().rpc_command(project, &req));
        }
    });
    let rows = detail_rows(j, rate);
    if rows.is_empty() {
        if j.state == JobState::Queued {
            ui.label(dim("Known once the job starts"));
        }
        return;
    }
    egui::Grid::new(("job-details-grid", &j.id))
        .num_columns(2)
        .spacing([12.0, 3.0])
        .show(ui, |ui| {
            for (name, text) in rows {
                ui.label(dim(name));
                match name {
                    "" => ui.label(dim(text)),
                    _ => ui.label(text),
                };
                ui.end_row();
            }
        });
}

fn job_warnings(j: &JobInfo) -> Vec<&str> {
    let mut lines: Vec<&str> = j
        .result
        .as_deref()
        .map(|r| r.result.warning_messages())
        .unwrap_or(&[])
        .iter()
        .map(String::as_str)
        .collect();
    lines.extend(j.details.not_heard.iter().map(String::as_str));
    lines
}

fn job_notes(j: &JobInfo) -> Vec<&str> {
    let mut lines: Vec<&str> = j.notes.iter().map(|n| n.message.as_str()).collect();
    if let Some(r) = j.result.as_deref() {
        for n in r.result.note_messages() {
            if !lines.contains(&n) {
                lines.push(n);
            }
        }
    }
    lines
}

fn job_method(j: &JobInfo) -> Option<&'static str> {
    match j.kind {
        JobKind::Export => Some("export.start"),
        JobKind::Proxy => Some("proxy.generate"),
        JobKind::Subtitles => Some("subtitles.transcribe"),
        JobKind::Words => Some("analyze.words"),
        JobKind::Transcript => Some("media.transcribe"),
        JobKind::Voices => Some("speakers.match"),
        JobKind::Retime => Some("subtitles.retime"),
        JobKind::WordTimes => Some("subtitles.time_words"),
        JobKind::Sync => Some("multicam.create"),
        JobKind::SmartSwitch => Some("multicam.smart_switch"),
        JobKind::Find => Some("motion.find"),
        JobKind::Track => Some("motion.track"),
        JobKind::MaskTrack => Some("grade.mask.track"),
        JobKind::MaskRetrack => Some("grade.mask.retrack"),
        JobKind::WindowTrack => Some("grade.window.track.run"),
        JobKind::Stabilize => Some("picture.stabilize"),
        JobKind::Lens => Some("picture.analyze_lens"),
        JobKind::Reframe => Some("picture.reframe"),
        JobKind::Analyze
        | JobKind::Measure
        | JobKind::EditNeed
        | JobKind::EditMeasure
        | JobKind::Command
        | JobKind::GuiChange
        | JobKind::ProjectMake
        | JobKind::Layout
        | JobKind::Masks
        | JobKind::Ducking
        | JobKind::Colors
        | JobKind::HistoryCompact
        | JobKind::HistoryPreview
        | JobKind::Thumbnails
        | JobKind::Waveforms
        | JobKind::RenderPlan
        | JobKind::RenderIndex
        | JobKind::RenderCache
        | JobKind::Wipe => None,
    }
}

fn details_text(j: &JobInfo, rate: Option<f64>) -> String {
    let state = match j.state {
        JobState::Queued => "queued",
        JobState::Running => "running",
        JobState::Paused => "paused",
        JobState::Done => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
    };
    let mut lines = vec![
        format!("{} ({}, {state})", j.title, j.id),
        format!(
            "vidcut {}, FFmpeg {}",
            bridge::ask().build(),
            bridge::ask().ffmpeg_version()
        ),
    ];
    if let Some(e) = &j.error {
        lines.push(format!("Error: {}", e.message));
    }
    for (name, text) in detail_rows(j, rate) {
        lines.push(match name {
            "" => format!("  {text}"),
            _ => format!("{name}: {text}"),
        });
    }
    lines.join("\n")
}

fn speech_of(j: &JobInfo) -> Option<SpeechNote> {
    if let Some(n) = &j.details.speech {
        return Some(n.clone());
    }
    match &j.result.as_deref()?.result {
        vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaTranscribe(a)) => {
            let m = a.media.first()?;
            Some(SpeechNote {
                model: m.model.clone(),
                find: m.find,
                device: Some(m.device.clone()),
                language: m.language.clone(),
                speakers_by: m.speakers_by.clone(),
            })
        }
        vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::AnalyzeWords(
            vidcut_commands::AnalyzeWordsAnswer::Mix(a),
        )) => Some(SpeechNote {
            model: a.model.clone(),
            find: Default::default(),
            device: Some(a.device.clone()),
            language: a.language.clone(),
            speakers_by: None,
        }),
        vidcut_commands::Answer::Subtitles(vidcut_commands::SubtitlesAnswer::Transcribe(a)) => {
            Some(SpeechNote {
                model: a.model.clone(),
                find: a.find,
                device: a.device.clone(),
                language: a.language.clone(),
                speakers_by: a.speakers_by.clone(),
            })
        }
        vidcut_commands::Answer::Subtitles(vidcut_commands::SubtitlesAnswer::TimeWords(a)) => {
            Some(SpeechNote {
                model: a.model.clone(),
                find: Default::default(),
                device: a.device.clone(),
                language: a.language.clone(),
                speakers_by: None,
            })
        }
        _ => None,
    }
}

fn speakers_name(by: &str) -> &str {
    match by {
        "moss" => "MOSS",
        "nemotron" => "Nemotron 3",
        "xai" => "xAI",
        "google" => "Google",
        by => by,
    }
}

fn speech_rows(n: &SpeechNote) -> Vec<(&'static str, String)> {
    let mut rows = vec![("Model", n.model.clone())];
    if let Some(device) = &n.device {
        rows.push(("Device", device.clone()));
    }
    let language = n
        .language
        .as_deref()
        .map_or("Auto".into(), crate::controls::text::language_label);
    rows.push(("Language", language));
    match n.speakers_by.as_deref() {
        Some("auto") => rows.push(("Speakers", "Automatic".into())),
        Some(by) => rows.push(("Speakers", format!("by {}", speakers_name(by)))),
        None => {}
    }
    let find = match n.find {
        FindSpeech::Voice => "Voice",
        FindSpeech::Sound => "Sound Level",
        FindSpeech::None => "None",
    };
    rows.push(("Find Speech By", find.into()));
    rows
}

fn detail_rows(j: &JobInfo, rate: Option<f64>) -> Vec<(&'static str, String)> {
    let d = &j.details;
    let mut rows = Vec::new();
    for o in &j.outputs {
        rows.push(("Writes", o.path.display().to_string()));
        for more in &o.more {
            rows.push(("Writes", more.display().to_string()));
        }
    }
    if let Some(n) = speech_of(j) {
        rows.extend(speech_rows(&n));
    }
    if let Some(v) = &d.video {
        let mut text = format!("{} · {}", v.encoder, v.pixel);
        if let Some(device) = &v.device {
            text += &format!(" on {device}");
        }
        if v.passes > 1 {
            text += &format!(" · {} passes", v.passes);
        }
        text += match v.gpu_frames_in {
            true => " · takes frames on the GPU",
            false => " · takes frames from memory",
        };
        rows.push(("Video", text));
    }
    if let Some(r) = &d.rounded {
        rows.push(("Size", r.message.clone()));
    }
    for t in &d.tried {
        rows.push(("Didn't open", t.text()));
    }
    for a in &d.audio {
        let mut text = format!("{} · {} Hz · {} ch", a.encoder, a.rate, a.channels);
        if d.audio.len() > 1 {
            text = format!("{} · {text}", a.bus);
        }
        if let Some(b) = a.bitrate {
            text += &format!(" · {} kb/s", b / 1000);
        }
        rows.push(("Audio", text));
        if let Some(w) = &a.widened {
            rows.push(("", w.clone()));
        }
        if let Some(l) = &a.loudness {
            let mut text = format!("gain {:+.1} dB", l.gain_db);
            if let Some(m) = l.measured {
                text = format!("measured {m:.1} LUFS, {text}");
            }
            if let Some(to) = l.loudness {
                text += &format!(", now {to:.1} LUFS");
            }
            rows.push(("Loudness", text));
        }
    }
    if let Some(c) = &d.color {
        rows.push(("Color", format!("{}, {}-bit", hdr_name(c.hdr), c.bit_depth)));
        rows.extend(c.why.iter().map(|why| ("", why.clone())));
    }
    if let Some(m) = &d.metadata {
        rows.push(("HDR Metadata", metadata_name(m.mode).into()));
        rows.extend(m.why.iter().map(|why| ("", why.clone())));
    }
    if let Some(decode) = decoded_on(&d.sources) {
        let files = match d.sources.len() {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        rows.push(("Decoding", format!("{files}: {decode}")));
        for s in &d.sources {
            let name = s.path.file_name().map_or_else(
                || s.path.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
            rows.push((
                "",
                match &s.went {
                    Some(went) => format!("{name}: {}, {went}", s.decoding),
                    None => format!("{name}: {}", s.decoding),
                },
            ));
        }
    }
    for (i, u) in d.upscaled.iter().enumerate() {
        let name = u.path.file_name().map_or_else(
            || u.path.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        rows.push((
            if i == 0 { "Upscale" } else { "" },
            format!("{name}: {}", u.how),
        ));
    }
    if d.gpu_frames > 0 || d.gpu_decoded > 0 {
        rows.push((
            "On the GPU",
            format!("{} frames decoded, {} made", d.gpu_decoded, d.gpu_frames),
        ));
    }
    if d.copied.down > 0 || d.copied.up > 0 {
        rows.push((
            "Copied",
            format!(
                "{} frames down ({}), {} up ({})",
                d.copied.down,
                mib(d.copied.down_bytes),
                d.copied.up,
                mib(d.copied.up_bytes)
            ),
        ));
    }
    if let Some(why) = &d.not_rewound {
        rows.push(("Not Rewound", why.clone()));
    }
    if let Some(fps) = d.fps {
        rows.push((
            "Speed",
            match rate {
                Some(r) if r > 0.0 => format!("{fps:.1} fps · {:.2}× real time", fps / r),
                _ => format!("{fps:.1} fps"),
            },
        ));
    }
    rows
}

fn decoded_on(sources: &[vidcut_project::export::notes::SourceNote]) -> Option<&'static str> {
    let on_gpu = sources.iter().filter(|s| s.decoding.gpu.is_some()).count();
    match (on_gpu, sources.len()) {
        (_, 0) => None,
        (0, _) => Some("CPU decode"),
        (g, n) if g == n => Some("GPU decode"),
        _ => Some("GPU and CPU decode"),
    }
}

fn hdr_name(hdr: HdrMode) -> &'static str {
    match hdr {
        HdrMode::Auto => "automatic",
        HdrMode::Sdr => "SDR",
        HdrMode::Pq => "HDR PQ",
        HdrMode::Hlg => "HDR HLG",
    }
}

fn metadata_name(metadata: HdrMetadata) -> &'static str {
    match metadata {
        HdrMetadata::Auto => "automatic",
        HdrMetadata::Static => "mastering display and light levels",
        HdrMetadata::Hdr10plus => "static and HDR10+",
        HdrMetadata::DolbyVision => "static and Dolby Vision",
        HdrMetadata::All => "static, HDR10+ and Dolby Vision",
        HdrMetadata::None => "none",
    }
}

fn mib(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn bypass_line(outputs: &[PlannedOutput]) -> Option<String> {
    let notes: Vec<_> = outputs.iter().filter_map(|o| o.bypass.as_ref()).collect();
    if notes.is_empty() {
        return None;
    }
    let up_to: i64 = notes.iter().map(|b| b.up_to).sum();
    if up_to > 0 {
        return Some(format!("copies up to {up_to} frames"));
    }
    let refused = |b: &&vidcut_commands::PlannedBypass| {
        let r = b.refused.first()?;
        let name = r.path.file_name()?.to_string_lossy();
        Some(format!("{name}: {}", r.why))
    };
    let why = notes
        .iter()
        .find_map(|b| b.why_not.clone())
        .or_else(|| notes.iter().find_map(refused));
    Some(match why {
        Some(why) => format!("copies nothing: {why}"),
        None => "copies nothing".into(),
    })
}

fn plan_view(ui: &mut egui::Ui, d: &Render) -> Option<Vec<String>> {
    let mut action = None;
    ui.label(dim("Plan"));
    match &d.plan_result {
        None => {
            ui.label(dim("planning…"));
        }
        Some(Err(e)) => {
            ui.label(RichText::new(e).color(theme::colors().error));
        }
        Some(Ok(ExportPlanAnswer::Timeline(_))) => {}
        Some(Ok(ExportPlanAnswer::Media(plan))) => {
            match plan.video_encoder.as_ref() {
                None => {}
                Some(PlannedEncoder::Failed { error }) => {
                    ui.label(
                        RichText::new(format!("video encoder unavailable: {error}"))
                            .color(theme::colors().error),
                    );
                }
                Some(PlannedEncoder::Ready {
                    name,
                    pixel,
                    device,
                    ..
                }) => {
                    ui.label(format!(
                        "video: {name} ({pixel}){}",
                        device
                            .as_deref()
                            .map(|d| format!(" on {d}"))
                            .unwrap_or_default()
                    ));
                }
            }
            let outputs: &[PlannedOutput] = &plan.outputs;
            if let Some(line) = outputs
                .iter()
                .find_map(|o| o.rounded.as_ref().map(|r| r.message.as_str()))
            {
                ui.label(dim(line));
            }
            if let Some(line) = color_line(outputs) {
                ui.label(line.0);
            }
            if let Some(line) = metadata_line(outputs) {
                ui.label(dim(line.0));
            }
            let files: Vec<(&Path, i64, Option<&PlannedEncoder>)> = outputs
                .iter()
                .flat_map(|o| {
                    let first =
                        std::iter::once((o.path.as_path(), o.frames, None::<&PlannedEncoder>));
                    let more = o
                        .more
                        .iter()
                        .map(|m| (m.path.as_path(), o.frames, m.video_encoder.as_ref()));
                    first.chain(more)
                })
                .collect();
            let frames: i64 = outputs.iter().map(|o| o.frames).sum();
            ui.label(format!("{} file(s), {frames} frames", files.len()));
            if let Some(line) = bypass_line(outputs) {
                ui.label(dim(line));
            }
            for (path, frames, enc) in files.iter().take(4) {
                ui.label(dim(format!("{}  ({frames} frames)", path.display())));
                if let Some(PlannedEncoder::Failed { error }) = enc {
                    let line = format!("video encoder unavailable: {error}");
                    ui.label(RichText::new(line).color(theme::colors().error));
                }
            }
            if files.len() > 4 {
                ui.label(dim(format!("… and {} more", files.len() - 4)));
            }
            for note in &plan.notes {
                if note.code == "subtitles_cut_off" {
                    ui.colored_label(ui.visuals().warn_fg_color, &note.message);
                    continue;
                }
                if note.code == "proxy_media" {
                    ui.label(dim(&note.message));
                    continue;
                }
                if note.code != "hdr_tone_mapped" {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(dim(&note.message));
                    if !note.set.is_empty() && ui.small_button("Export HDR").clicked() {
                        action = Some(note.set.clone());
                    }
                });
            }
        }
    }
    action
}

fn color_line(outputs: &[PlannedOutput]) -> Option<(String, String)> {
    let mut kinds: Vec<String> = Vec::new();
    let mut why = Vec::new();
    for c in outputs.iter().filter_map(|o| o.color.as_ref()) {
        let range = match c.hdr {
            HdrMode::Pq => "HDR (PQ)",
            HdrMode::Hlg => "HDR (HLG)",
            _ => "SDR",
        };
        let kind = format!("{range}, {}-bit", c.bit_depth);
        if !kinds.contains(&kind) {
            kinds.push(kind);
            why.extend(c.why.iter().cloned());
        }
    }
    (!kinds.is_empty()).then(|| (kinds.join(" / "), why.join("\n")))
}

fn metadata_line(outputs: &[PlannedOutput]) -> Option<(String, String)> {
    let mut kinds: Vec<String> = Vec::new();
    let mut why = Vec::new();
    for m in outputs
        .iter()
        .filter_map(|o| o.metadata.as_ref())
        .filter(|m| vidcut_project::export::metadata::shown(m))
    {
        let words = vidcut_project::export::metadata::words(m);
        if !kinds.contains(&words) {
            kinds.push(words);
            why.extend(m.why.iter().cloned());
        }
    }
    (!kinds.is_empty()).then(|| (kinds.join(" / "), why.join("\n")))
}

fn keep_hdr(d: &mut Render, set: &[String]) {
    let Ok(set) = set
        .iter()
        .map(|s| s.parse::<ExportOverride>())
        .collect::<Result<Vec<_>, _>>()
    else {
        return;
    };
    let mut settings = d.settings.clone();
    if apply_overrides(&mut settings, &set).is_ok() {
        d.settings = settings;
        fit_codecs(&mut d.settings);
    }
}

fn passes_row(
    ui: &mut egui::Ui,
    v: &mut VideoSettings,
    planned: Option<&PlannedEncoder>,
    auto: String,
) {
    use vidcut_project::export::{FirstPass, Multipass};
    let label = |p: Option<u8>| match p {
        None => auto.clone(),
        Some(n) => n.to_string(),
    };
    ui.label(dim("passes"));
    crate::controls::dialog::pick(
        ui,
        "export-passes",
        &mut v.passes,
        [None, Some(1), Some(2)],
        label,
    );
    let ready = match planned {
        Some(PlannedEncoder::Ready { name, passes, .. }) => Some((name.as_str(), *passes)),
        _ => None,
    };
    let first_pass = matches!(ready, Some((name, PlannedPasses::TwoRuns { .. })) if name != "libsvtav1")
        || (ready.is_none() && v.first_pass == FirstPass::Full);
    if first_pass {
        ui.label(dim("first pass"));
        crate::controls::dialog::pick(
            ui,
            "export-first-pass",
            &mut v.first_pass,
            [FirstPass::Fast, FirstPass::Full],
            |f| first_pass_name(f).to_string(),
        );
    }
    if matches!(ready, Some((_, PlannedPasses::TwoInside))) {
        ui.label(dim("first look"));
        crate::controls::dialog::pick(
            ui,
            "export-multipass",
            &mut v.multipass,
            [Multipass::Quarter, Multipass::Full],
            |m| multipass_name(m).to_string(),
        );
    }
    if matches!(ready, Some((name, _)) if name.ends_with("_nvenc")) {
        ui.label(dim("lookahead"));
        let mut n = v
            .lookahead
            .unwrap_or(vidcut_project::export::DEFAULT_LOOKAHEAD);
        let max = vidcut_project::export::MAX_LOOKAHEAD;
        if ui
            .add(Number::new(&mut n).range(0..=max).suffix(" frames"))
            .changed()
        {
            v.lookahead = (n != vidcut_project::export::DEFAULT_LOOKAHEAD).then_some(n);
        }
    }
}

fn auto_label_of<T>(items: &[T], show: impl Fn(&T) -> Option<String>) -> String {
    let mut picks: Vec<String> = Vec::new();
    for p in items.iter().filter_map(show) {
        if !picks.contains(&p) {
            picks.push(p);
        }
    }
    match picks.is_empty() {
        true => "auto".to_string(),
        false => format!("auto ({})", picks.join(" / ")),
    }
}

fn why_video(
    can: Option<&EncodersListAnswer>,
    codec: VideoCodec,
    encoder: EncoderChoice,
) -> Option<String> {
    can?.video
        .get(video_codec_name(codec))?
        .get(encoder_name(encoder))?
        .clone()
}

fn why_audio(can: Option<&EncodersListAnswer>, codec: AudioCodec) -> Option<String> {
    can?.audio.get(audio_codec_name(codec))?.clone()
}

fn choice<T: PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    value: T,
    text: String,
    why: Option<String>,
) -> egui::Response {
    let text = match &why {
        Some(why) => format!("{text} · {why}"),
        None => text,
    };
    ui.add_enabled_ui(why.is_none(), |ui| {
        ui.selectable_value(current, value, text)
    })
    .inner
}

fn subtitles_form(
    ui: &mut egui::Ui,
    d: &mut Render,
    tracks: &[(SubtitleTrackRef, String, bool)],
    has_nested: bool,
) {
    let mut on = d.subtitles.is_some();
    if ui.checkbox(&mut on, "Export subtitles").changed() {
        d.subtitles = on.then_some(if tracks.is_empty() && has_nested {
            SubtitlesAs::Burn
        } else {
            SubtitlesAs::File
        });
        if on && d.subtitle_tracks.is_empty() {
            let shown = tracks.iter().find(|t| t.2).or(tracks.first());
            d.subtitle_tracks = shown.map(|t| t.0.clone()).into_iter().collect();
        }
    }
    let Some(mut how) = d.subtitles else {
        return;
    };
    let no_host = tracks.is_empty().then(|| "No subtitle track".to_string());
    egui::Grid::new("export-subtitles")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("As");
            ui.horizontal(|ui| {
                choice(
                    ui,
                    &mut how,
                    SubtitlesAs::File,
                    "Separate files".into(),
                    no_host.clone(),
                );
                let stream_why = no_host.clone().or_else(|| {
                    d.settings.container.subtitle_codec().is_none().then(|| {
                        format!(
                            ".{} files hold no subtitle streams",
                            d.settings.container.extension()
                        )
                    })
                });
                choice(
                    ui,
                    &mut how,
                    SubtitlesAs::Stream,
                    "Embedded in the file".into(),
                    stream_why,
                );
                let burn_why = d
                    .settings
                    .video
                    .is_none()
                    .then(|| "an export without video has no picture to burn them into".into());
                choice(
                    ui,
                    &mut how,
                    SubtitlesAs::Burn,
                    "Burned into the video".into(),
                    burn_why,
                );
            });
            ui.end_row();
            if how == SubtitlesAs::File && !tracks.is_empty() {
                ui.label("Files");
                ui.horizontal(|ui| {
                    for (format, name) in [
                        (SubtitleFormat::Srt, "SRT"),
                        (SubtitleFormat::Vtt, "WebVTT"),
                        (SubtitleFormat::Ttml, "TTML (IMSC1)"),
                    ] {
                        ui.selectable_value(&mut d.subtitle_format, format, name);
                    }
                });
                ui.end_row();
            }
            if !tracks.is_empty() {
                ui.label(if how == SubtitlesAs::Burn {
                    "Track"
                } else {
                    "Tracks"
                });
                ui.horizontal_wrapped(|ui| {
                    let mut chosen = d.subtitle_tracks.clone();
                    for (id, name, _) in tracks {
                        if how == SubtitlesAs::Burn {
                            let on = chosen.first() == Some(id);
                            if ui.radio(on, name).clicked() {
                                chosen = vec![id.clone()];
                            }
                        } else {
                            let mut on = chosen.contains(id);
                            if ui.checkbox(&mut on, name).changed() {
                                if on {
                                    chosen.push(id.clone());
                                } else {
                                    chosen.retain(|c| c != id);
                                }
                            }
                        }
                    }
                    if how == SubtitlesAs::Burn {
                        chosen.truncate(1);
                    }
                    d.subtitle_tracks = tracks
                        .iter()
                        .filter(|t| chosen.contains(&t.0))
                        .map(|t| t.0.clone())
                        .collect();
                });
                ui.end_row();
            }
        });
    d.subtitles = Some(how);
}

fn new_video(c: Container) -> VideoSettings {
    VideoSettings {
        codec: video_codecs(c)[0],
        encoder: EncoderChoice::Auto,
        quality: Some(20),
        bitrate: None,
        speed: None,
        profile: None,
        bit_depth: None,
        width: None,
        height: None,
        hdr: HdrMode::Auto,
        passes: None,
        first_pass: Default::default(),
        multipass: Default::default(),
        lookahead: None,
        hdr_metadata: Default::default(),
        mastering_display: None,
        max_cll: None,
        hdr_values: Default::default(),
        manual_hdr: Default::default(),
        alpha: false,
        alpha_mode: Default::default(),
        filename_digits: None,
        first_frame: None,
        compression_level: None,
        bypass_reencode: false,
        use_proxy_media: false,
        flat_pass: Default::default(),
        force_debayer_highest_quality: true,
    }
}

fn format_row(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::row(ui, "Export Video", |ui| {
        let mut on = d.settings.video.is_some();
        let sequence = d.settings.container.image_sequence();
        let can_choose = !d.settings.container.audio_only() && !sequence && d.more.is_empty();
        let r = ui.add_enabled(can_choose, egui::Checkbox::without_text(&mut on));
        if !can_choose && d.more.is_empty() {
            crate::controls::dialog::why(
                ui,
                format!(
                    "{} holds only {}",
                    d.settings.container.extension().to_uppercase(),
                    if sequence { "frames" } else { "sound" },
                ),
            );
        }
        if r.changed() {
            if on {
                d.settings.video = d
                    .stashed_video
                    .take()
                    .or(d.base.video.clone())
                    .or(Some(new_video(d.settings.container)));
                fit_codecs(&mut d.settings);
            } else {
                d.stashed_video = d.settings.video.take();
            }
        }
    });
    crate::controls::dialog::row(ui, "Format", |ui| {
        let before = d.settings.container;
        egui::ComboBox::from_id_salt("export-container")
            .selected_text(d.settings.container.extension())
            .show_ui(ui, |ui| {
                for c in CONTAINERS {
                    if d.more.is_empty() || !c.audio_only() {
                        ui.selectable_value(&mut d.settings.container, c, c.extension());
                    }
                }
            });
        if d.settings.container != before {
            if d.settings.container.audio_only() && d.settings.video.is_some() {
                d.stashed_video = d.settings.video.take();
            } else if !d.settings.container.audio_only()
                && (before.audio_only() || d.settings.container.image_sequence())
                && d.settings.video.is_none()
            {
                let c = d.settings.container;
                d.settings.video = (d.stashed_video.take())
                    .or(d.base.video.clone())
                    .or(c.image_sequence().then(|| new_video(c)));
            }
            if before.image_sequence() && d.settings.audio.is_none() {
                d.settings.audio = d.base.audio.clone();
            }
            fit_codecs(&mut d.settings);
        }
    });
}

pub(crate) fn more_tab(ui: &mut egui::Ui, d: &mut Render, can: Option<&EncodersListAnswer>) {
    let k = d.output_tab.saturating_sub(1);
    let planned = d
        .plan_result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|p| match p {
            ExportPlanAnswer::Media(m) => m.outputs.first()?.more.get(k)?.video_encoder.as_ref(),
            ExportPlanAnswer::Timeline(_) => None,
        });
    let Some(m) = d.more.get_mut(k) else {
        return;
    };
    let create = ui.button("Create Additional Output").clicked();
    crate::controls::dialog::form(ui, "export-more", |ui| {
        crate::controls::dialog::row(ui, "Video Format", |ui| {
            let before = m.container;
            crate::controls::dialog::pick(
                ui,
                "export-more-container",
                &mut m.container,
                CONTAINERS.into_iter().filter(|c| !c.audio_only()),
                |c| c.extension(),
            );
            if m.container != before && !m.container.takes_video(m.codec) {
                m.codec = video_codecs(m.container)[0];
                m.profile = None;
            }
        });
        crate::controls::dialog::row(ui, "Codec", |ui| {
            egui::ComboBox::from_id_salt("export-more-vcodec")
                .selected_text(video_codec_name(m.codec))
                .show_ui(ui, |ui| {
                    for c in video_codecs(m.container) {
                        let why = why_video(can, *c, m.encoder);
                        if choice(ui, &mut m.codec, *c, video_codec_name(*c).to_string(), why)
                            .changed()
                        {
                            m.profile = None;
                        }
                    }
                });
        });
        if fixed_format(m.codec) {
            crate::controls::dialog::row(ui, "Type", |ui| {
                let usual = usual_profile(m.codec, planned);
                egui::ComboBox::from_id_salt("export-more-profile")
                    .selected_text(m.profile.clone().unwrap_or(usual.clone()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut m.profile, None, usual);
                        for p in profiles(m.codec) {
                            ui.selectable_value(&mut m.profile, Some(p.to_string()), *p);
                        }
                    });
            });
        } else {
            crate::controls::dialog::row(ui, "Encoder", |ui| {
                let auto = match planned {
                    Some(PlannedEncoder::Ready { kind, .. }) => format!("auto ({kind})"),
                    _ => "auto".to_string(),
                };
                let encoder = |e: &EncoderChoice| match e {
                    EncoderChoice::Auto => auto.clone(),
                    _ => encoder_name(*e).to_string(),
                };
                egui::ComboBox::from_id_salt("export-more-encoder")
                    .selected_text(encoder(&m.encoder))
                    .show_ui(ui, |ui| {
                        for &e in [EncoderChoice::Auto, EncoderChoice::Cpu]
                            .iter()
                            .chain(GPU_ENCODERS)
                        {
                            let why = why_video(can, m.codec, e);
                            choice(ui, &mut m.encoder, e, encoder(&e), why);
                        }
                    });
            });
        }
        crate::controls::dialog::row(ui, "Data Burn-In", |ui| {
            let label = |b: DataBurnIn| match b {
                DataBurnIn::SameAsProject => "Same as Project",
                DataBurnIn::None => "None",
            };
            crate::controls::dialog::pick(
                ui,
                "export-more-burn-in",
                &mut m.data_burn_in,
                [DataBurnIn::SameAsProject, DataBurnIn::None],
                label,
            );
        });
        crate::controls::dialog::row(ui, "File Subfolder", |ui| {
            let mut text = m.folder.clone().unwrap_or_default();
            let edit = egui::TextEdit::singleline(&mut text).desired_width(220.0);
            if ui.add(edit).changed() {
                m.folder = (!text.trim().is_empty()).then_some(text);
            }
        });
    });
    let delete = ui.button("Delete Output").clicked();
    if create {
        d.more.push(MoreOutput::default());
    }
    if delete {
        d.more.remove(k);
        d.output_tab = k;
    }
}

pub(crate) fn video_tab(
    ui: &mut egui::Ui,
    d: &mut Render,
    can: Option<&EncodersListAnswer>,
    size: (u32, u32),
    fps: f64,
) {
    let plan: Option<&ExportMediaPlan> = d
        .plan_result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|p| match p {
            ExportPlanAnswer::Media(m) => Some(m.as_ref()),
            ExportPlanAnswer::Timeline(_) => None,
        });
    let planned: Option<PlannedEncoder> = plan.and_then(|p| p.video_encoder.clone());
    let picked: Option<AutoPicks> = plan.and_then(|p| p.auto.clone());
    let mut drops: Vec<&str> = Vec::new();
    for m in plan
        .into_iter()
        .flat_map(|p| p.outputs.iter())
        .filter_map(|o| o.metadata.as_ref())
    {
        for line in vidcut_project::export::metadata::graded_drops(m) {
            if !drops.contains(&line) {
                drops.push(line);
            }
        }
    }
    crate::controls::dialog::form(ui, "export-video", |ui| {
        format_row(ui, d);
        let container = d.settings.container;
        let per_clip = d.per_clip;
        let timeline_effects = &mut d.timeline_effects;
        let source_resolution = &mut d.source_resolution;
        let bpp_locked = &mut d.bpp_locked;
        let target_bpp = &mut d.target_bpp;
        let Some(v) = &mut d.settings.video else {
            return;
        };
        let prev_dim = (v.width, v.height);
        let (out_w, out_h) = (v.width.unwrap_or(size.0), v.height.unwrap_or(size.1));
        crate::controls::dialog::row(ui, "Codec", |ui| {
            egui::ComboBox::from_id_salt("export-vcodec")
                .selected_text(video_codec_name(v.codec))
                .show_ui(ui, |ui| {
                    for c in video_codecs(container) {
                        let why = why_video(can, *c, v.encoder);
                        if choice(ui, &mut v.codec, *c, video_codec_name(*c).to_string(), why)
                            .changed()
                        {
                            v.profile = None;
                            fit_quality(v);
                            if fixed_format(*c) {
                                v.bit_depth = None;
                            }
                        }
                    }
                });
        });
        crate::controls::dialog::row(ui, "Encoder", |ui| {
            let auto = auto_label_of(picked.as_ref().map_or(&[], |p| p.encoder.as_slice()), |e| {
                Some(e.clone())
            });
            let encoder = |e: &EncoderChoice| match e {
                EncoderChoice::Auto => auto.clone(),
                _ => encoder_name(*e).to_string(),
            };
            egui::ComboBox::from_id_salt("export-encoder")
                .selected_text(encoder(&v.encoder))
                .show_ui(ui, |ui| {
                    for &e in [EncoderChoice::Auto, EncoderChoice::Cpu]
                        .iter()
                        .chain(GPU_ENCODERS)
                    {
                        let why = why_video(can, v.codec, e);
                        choice(ui, &mut v.encoder, e, encoder(&e), why);
                    }
                });
        });
        crate::controls::dialog::row(ui, "Rate Control", |ui| {
            let mut by_quality = v.bitrate.is_none();
            let bitrate_only = vidcut_project::export::bitrate_only(v.codec, v.encoder);
            let quality = ui
                .add_enabled_ui(!bitrate_only, |ui| {
                    ui.radio_value(&mut by_quality, true, "Quality")
                })
                .inner;
            if quality.changed() {
                v.bitrate = None;
                v.quality = v.quality.or(Some(20));
                v.passes = None;
            }
            if ui.radio_value(&mut by_quality, false, "Bitrate").changed() {
                v.bitrate = Some(20_000_000);
                v.quality = None;
            }
            if bitrate_only {
                crate::controls::dialog::why(
                    ui,
                    format!("{} takes only a bitrate", v.encoder.title()),
                );
            }
        });
        if v.bitrate.is_none() {
            crate::controls::dialog::row(ui, "Quality", |ui| {
                let mut q = v.quality.unwrap_or(20);
                if ui
                    .add(Number::new(&mut q).range(0..=v.codec.worst_quality()))
                    .changed()
                {
                    v.quality = Some(q);
                }
            });
        } else {
            crate::controls::dialog::row(ui, "Bitrate", |ui| {
                let mut mbps = v.bitrate.unwrap_or(20_000_000) as f64 / 1e6;
                if ui
                    .add(
                        Number::new(&mut mbps)
                            .range(0.1..=500.0)
                            .speed(0.1)
                            .suffix(" Mb/s"),
                    )
                    .changed()
                {
                    let br = (mbps * 1e6).round() as u64;
                    v.bitrate = Some(br);
                    *target_bpp = bpp_from_bitrate(out_w, out_h, fps, br);
                }
            });
            if !fixed_format(v.codec) {
                crate::controls::dialog::row(ui, "Target BPP", |ui| {
                    let cur = bpp_from_bitrate(out_w, out_h, fps, v.bitrate.unwrap_or(20_000_000));
                    if !*bpp_locked {
                        *target_bpp = cur;
                    }
                    let resp = ui.add(
                        Number::new(target_bpp)
                            .range(0.01..=2.0)
                            .speed(0.005)
                            .fixed_decimals(3),
                    );
                    if resp.changed() {
                        v.bitrate = Some(
                            bitrate_from_bpp(out_w, out_h, fps, *target_bpp)
                                .clamp(100_000, 500_000_000),
                        );
                    }
                    if ui.toggle_value(bpp_locked, "Lock").clicked() && *bpp_locked {
                        *target_bpp =
                            bpp_from_bitrate(out_w, out_h, fps, v.bitrate.unwrap_or(20_000_000));
                    }
                });
            }
        }
        if v.bitrate.is_some() && !fixed_format(v.codec) {
            let auto = auto_label_of(picked.as_ref().map_or(&[], |p| p.passes.as_slice()), |p| {
                Some(match p {
                    PlannedPasses::One => "1".to_string(),
                    PlannedPasses::TwoRuns { .. } | PlannedPasses::TwoInside => "2".to_string(),
                })
            });
            crate::controls::dialog::row(ui, "Passes", |ui| {
                passes_row(ui, v, planned.as_ref(), auto)
            });
        }
        if per_clip {
            crate::controls::dialog::row(ui, "", |ui| {
                ui.checkbox(timeline_effects, "Render Timeline Effects")
            });
            crate::controls::dialog::row(ui, "", |ui| {
                ui.checkbox(source_resolution, "Render at Source Resolution")
            });
        }
        let at_source = per_clip && *source_resolution;
        crate::controls::dialog::row(ui, "Resolution", |ui| {
            ui.add_enabled_ui(!at_source, |ui| {
                let mut custom = !at_source && v.width.is_some();
                if ui
                    .radio_value(
                        &mut custom,
                        false,
                        format!("Timeline ({}×{})", size.0, size.1),
                    )
                    .changed()
                {
                    v.width = None;
                    v.height = None;
                }
                if ui.radio_value(&mut custom, true, "Custom").changed() {
                    v.width = Some(size.0);
                    v.height = Some(size.1);
                }
            });
        });
        if !at_source && let (Some(w), Some(h)) = (&mut v.width, &mut v.height) {
            crate::controls::dialog::row(ui, "", |ui| {
                let (low, high) = vidcut_project::model::TIMELINE_SIDE;
                ui.add(Number::new(w).range(low..=high));
                ui.label("×");
                ui.add(Number::new(h).range(low..=high));
            });
            crate::controls::dialog::row(ui, "", |ui| {
                let mut vertical = *h > *w;
                if ui
                    .checkbox(&mut vertical, "Use Vertical Resolution")
                    .changed()
                {
                    std::mem::swap(w, h);
                }
            });
        }
        let options = profiles(v.codec);
        let levels_before = v.compression_levels();
        if !options.is_empty() {
            crate::controls::dialog::row(ui, "Profile", |ui| {
                let usual = usual_profile(v.codec, planned.as_ref());
                egui::ComboBox::from_id_salt("export-profile")
                    .selected_text(v.profile.clone().unwrap_or(usual.clone()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut v.profile, None, usual);
                        for p in options {
                            ui.selectable_value(&mut v.profile, Some(p.to_string()), *p);
                        }
                    });
            });
        }
        if v.compression_levels() != levels_before {
            v.compression_level = None;
        }
        if let Some((default, range)) = v.compression_levels() {
            crate::controls::dialog::row(ui, "Compression Level", |ui| {
                let mut level = v.compression_level.unwrap_or(default);
                if ui.add(Number::new(&mut level).range(range)).changed() {
                    v.compression_level = Some(level);
                }
                if v.exr_zip() && level == 0 {
                    crate::controls::dialog::why(ui, "0 uses level 4");
                }
            });
        } else {
            v.compression_level = None;
        }
        if !fixed_format(v.codec) {
            crate::controls::dialog::row(ui, "Bit Depth", |ui| {
                let auto = auto_label_of(
                    picked.as_ref().map_or(&[], |p| p.bit_depth.as_slice()),
                    |b| Some(b.to_string()),
                );
                egui::ComboBox::from_id_salt("export-depth")
                    .selected_text(v.bit_depth.map_or(auto.clone(), |b| b.to_string()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut v.bit_depth, None, auto);
                        ui.selectable_value(&mut v.bit_depth, Some(8), "8");
                        ui.selectable_value(&mut v.bit_depth, Some(10), "10");
                    });
            });
        }
        if v.holds_alpha() {
            crate::controls::dialog::row(ui, "Export Alpha", |ui| {
                ui.add(egui::Checkbox::without_text(&mut v.alpha));
                if v.alpha {
                    let modes = v.alpha_modes().iter().copied();
                    crate::controls::dialog::pick(
                        ui,
                        "export-alpha-mode",
                        &mut v.alpha_mode,
                        modes,
                        |m| m.title(),
                    );
                }
            });
        } else {
            v.alpha = false;
        }
        if *bpp_locked
            && v.bitrate.is_some()
            && !fixed_format(v.codec)
            && (v.width, v.height) != prev_dim
        {
            let (nw, nh) = (v.width.unwrap_or(size.0), v.height.unwrap_or(size.1));
            v.bitrate =
                Some(bitrate_from_bpp(nw, nh, fps, *target_bpp).clamp(100_000, 500_000_000));
        }
    });
    let Some(v) = &mut d.settings.video else {
        return;
    };
    egui::CollapsingHeader::new("Advanced Settings")
        .id_salt("export-video-advanced")
        .default_open(false)
        .show_unindented(ui, |ui| {
            crate::controls::dialog::form(ui, "export-video-advanced-form", |ui| {
                video_advanced(ui, v, picked.as_ref(), planned.as_ref(), &drops)
            });
        });
}

fn automatic_hdr_rows(
    ui: &mut egui::Ui,
    v: &mut VideoSettings,
    picked: Option<&AutoPicks>,
    drops: &[&str],
) {
    use vidcut_project::export::HdrMetadata as M;
    let kind = |m: M| match m {
        M::Auto => "auto",
        M::Static => "HDR10 only",
        M::Hdr10plus => "HDR10 + HDR10+",
        M::DolbyVision => "HDR10 + Dolby Vision",
        M::All => "HDR10 + HDR10+ + DV",
        M::None => "none",
    };
    let auto = auto_label_of(picked.map_or(&[], |p| p.metadata.as_slice()), |m| {
        Some(kind(*m).to_string())
    });
    let label = |m: M| match m {
        M::Auto => auto.clone(),
        m => kind(m).to_string(),
    };
    crate::controls::dialog::row(ui, "Include", |ui| {
        egui::ComboBox::from_id_salt("export-hdr-metadata")
            .selected_text(label(v.hdr_metadata))
            .show_ui(ui, |ui| {
                for m in [
                    M::Auto,
                    M::Static,
                    M::Hdr10plus,
                    M::DolbyVision,
                    M::All,
                    M::None,
                ] {
                    ui.selectable_value(&mut v.hdr_metadata, m, label(m));
                }
            });
    });
    for line in drops {
        crate::controls::dialog::row(ui, "", |ui| ui.label(dim(*line)));
    }
}

fn manual_hdr_rows(
    ui: &mut egui::Ui,
    m: &mut vidcut_project::export::ManualHdr,
    carries_hdr10plus: bool,
) {
    use vidcut_project::export::{
        DolbyVisionDisplay, LIGHT_LEVELS, MASTERING_BLACKS, MASTERING_PEAKS,
        MasteringPrimaries as P,
    };
    crate::controls::dialog::row(ui, "Embed HDR10 Metadata", |ui| {
        ui.add(egui::Checkbox::without_text(&mut m.embed))
    });
    if !m.embed {
        return;
    }
    crate::controls::dialog::row(ui, "Mastering Display", |ui| {
        let selected = m
            .dolby_vision_display
            .map_or("Custom", DolbyVisionDisplay::label);
        egui::ComboBox::from_id_salt("export-dv-display")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut m.dolby_vision_display, None, "Custom");
                for d in DolbyVisionDisplay::ALL {
                    ui.selectable_value(&mut m.dolby_vision_display, Some(d), d.label());
                }
            });
    });
    let custom_display = m.dolby_vision_display.is_none();
    let mut primaries = m.primaries();
    crate::controls::dialog::row(ui, "Primaries", |ui| {
        ui.add_enabled_ui(custom_display, |ui| {
            crate::controls::dialog::switch(ui, |ui| {
                ui.selectable_value(&mut primaries, P::Output, "Output Colors");
                ui.selectable_value(&mut primaries, P::P3, "P3 D65");
            })
        })
    });
    if custom_display && primaries != m.primaries() {
        m.primaries = Some(primaries);
    }
    let nits = " cd/m²";
    let whole = |ui: &mut egui::Ui,
                 label: &str,
                 value: u32,
                 range: std::ops::RangeInclusive<u32>,
                 enabled: bool| {
        let mut n = value;
        let changed = crate::controls::dialog::row(ui, label, |ui| {
            ui.add_enabled(enabled, Number::new(&mut n).range(range).suffix(nits))
                .changed()
        });
        (enabled && changed).then_some(n)
    };
    if let Some(n) = whole(
        ui,
        "Max Luminance",
        m.max_nits(),
        MASTERING_PEAKS,
        custom_display,
    ) {
        m.max_nits = Some(n);
    }
    let mut least = m.min_nits();
    let changed = crate::controls::dialog::row(ui, "Min Luminance", |ui| {
        ui.add_enabled(
            custom_display,
            Number::new(&mut least)
                .range(MASTERING_BLACKS)
                .speed(0.0001)
                .fixed_decimals(4)
                .suffix(nits),
        )
        .changed()
    });
    if custom_display && changed {
        m.min_nits = Some(least);
    }
    if let Some(n) = whole(ui, "MaxCLL", m.max_cll(), LIGHT_LEVELS, true) {
        m.max_cll = Some(n);
        if m.max_fall() > n {
            m.max_fall = Some(n);
        }
    }
    let fall = *LIGHT_LEVELS.start()..=m.max_cll();
    if let Some(n) = whole(ui, "MaxFALL", m.max_fall(), fall, true) {
        m.max_fall = Some(n);
    }
    if carries_hdr10plus {
        crate::controls::dialog::row(ui, "Analyze Shots for HDR10+", |ui| {
            ui.add(egui::Checkbox::without_text(&mut m.hdr10plus))
        });
    }
}

fn video_advanced(
    ui: &mut egui::Ui,
    v: &mut VideoSettings,
    picked: Option<&AutoPicks>,
    planned: Option<&PlannedEncoder>,
    drops: &[&str],
) {
    if vidcut_project::export::color::carries_hdr(v.codec) {
        let range = |h: HdrMode| match h {
            HdrMode::Pq => "HDR (PQ)",
            HdrMode::Hlg => "HDR (HLG)",
            _ => "SDR",
        };
        let auto = auto_label_of(picked.map_or(&[], |p| p.hdr.as_slice()), |h| {
            Some(range(*h).to_string())
        });
        let label = |h: HdrMode| match h {
            HdrMode::Auto => auto.clone(),
            HdrMode::Sdr => "SDR".to_string(),
            HdrMode::Pq => "HDR (PQ)".to_string(),
            HdrMode::Hlg => "HDR (HLG)".to_string(),
        };
        crate::controls::dialog::row(ui, "Dynamic Range", |ui| {
            crate::controls::dialog::pick(
                ui,
                "export-hdr",
                &mut v.hdr,
                [HdrMode::Auto, HdrMode::Sdr, HdrMode::Pq, HdrMode::Hlg],
                label,
            );
        });
        if v.hdr.transfer().is_some() && v.bit_depth == Some(8) {
            v.bit_depth = None;
        }
        if v.hdr != HdrMode::Sdr && v.image_bits().is_none() {
            use vidcut_project::export::{HdrMetadata as M, HdrValues};
            let mut values = v.hdr_values;
            crate::controls::dialog::row(ui, "HDR Metadata", |ui| {
                crate::controls::dialog::switch(ui, |ui| {
                    ui.selectable_value(&mut values, HdrValues::Automatic, "Automatic");
                    ui.selectable_value(&mut values, HdrValues::Manual, "Manual");
                })
            });
            if values != v.hdr_values {
                v.hdr_values = values;
                v.hdr_metadata = M::Auto;
                v.mastering_display = None;
                v.max_cll = None;
                v.manual_hdr = Default::default();
            }
            if values == HdrValues::Manual {
                let carries_hdr10plus = matches!(v.codec, VideoCodec::Hevc | VideoCodec::Av1);
                manual_hdr_rows(ui, &mut v.manual_hdr, carries_hdr10plus);
            } else {
                automatic_hdr_rows(ui, v, picked, drops);
            }
        }
    } else if v.hdr.transfer().is_some() {
        v.hdr = HdrMode::Auto;
    }
    crate::controls::dialog::row(ui, "Speed", |ui| {
        let mut speed = v.speed.clone().unwrap_or_default();
        if ui
            .add(
                egui::TextEdit::singleline(&mut speed)
                    .hint_text(match planned {
                        Some(PlannedEncoder::Ready {
                            speed: Some(speed), ..
                        }) => speed.as_str(),
                        _ => "default",
                    })
                    .desired_width(70.0),
            )
            .changed()
        {
            let s = speed.trim();
            v.speed = (!s.is_empty()).then(|| s.to_string());
        }
    });
    if v.image_bits().is_none() {
        crate::controls::dialog::row(ui, "", |ui| {
            ui.checkbox(&mut v.bypass_reencode, "Bypass Re-encode When Possible")
        });
    } else {
        v.bypass_reencode = false;
    }
    crate::controls::dialog::row(ui, "", |ui| {
        ui.checkbox(&mut v.use_proxy_media, "Use Proxy Media")
    });
    crate::controls::dialog::row(ui, "", |ui| {
        ui.checkbox(
            &mut v.force_debayer_highest_quality,
            "Force Debayer Highest Quality",
        )
    });
    crate::controls::dialog::row(ui, "Enable Flat Pass", |ui| {
        use vidcut_project::export::FlatPass;
        crate::controls::dialog::switch(ui, |ui| {
            ui.selectable_value(&mut v.flat_pass, FlatPass::Off, "Off");
            ui.selectable_value(&mut v.flat_pass, FlatPass::Clip, "With Clip Settings");
            ui.selectable_value(&mut v.flat_pass, FlatPass::Always, "Always On");
        });
    });
}

fn channel_text(c: u16) -> String {
    match c {
        1 => "mono".to_string(),
        2 => "stereo".to_string(),
        6 => "5.1".to_string(),
        n => format!("{n} ch"),
    }
}

fn bus_text(b: &Bus) -> String {
    format!("{} ({})", b.name, b.format.title())
}

fn output_track(ui: &mut egui::Ui, i: usize, t: &mut OutputTrack, buses: &[Bus]) {
    let bus = Bus::position(buses, t.bus).map(|k| &buses[k]);
    egui::ComboBox::from_id_salt(("export-output-track", i))
        .selected_text(bus.map_or_else(|| t.bus.to_string(), bus_text))
        .show_ui(ui, |ui| {
            for b in buses {
                ui.selectable_value(&mut t.bus, b.id, bus_text(b));
            }
        });
    let bus = Bus::position(buses, t.bus).map(|k| &buses[k]);
    let all = bus.map_or(0, |b| b.format.channels());
    let all = u16::try_from(all).unwrap_or(u16::MAX);
    egui::ComboBox::from_id_salt(("export-output-channels", i))
        .selected_text(t.channels.map_or(channel_text(all), channel_text))
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut t.channels,
                None,
                format!("bus ({})", channel_text(all)),
            );
            for c in 1..=vidcut_project::model::Settings::MOST_CHANNELS {
                ui.selectable_value(&mut t.channels, Some(c), channel_text(c));
            }
        });
}

pub(crate) fn audio_tab(
    ui: &mut egui::Ui,
    d: &mut Render,
    can: Option<&EncodersListAnswer>,
    audio: (u32, &[Bus]),
) {
    crate::controls::dialog::form(ui, "export-audio", |ui| {
        crate::controls::dialog::row(ui, "Export Audio", |ui| {
            let mut on = d.settings.audio.is_some();
            let can_hold = !audio_codecs(d.settings.container).is_empty();
            let r = ui.add_enabled(can_hold, egui::Checkbox::without_text(&mut on));
            if !can_hold {
                crate::controls::dialog::why(ui, "Frames hold no sound");
            }
            if r.changed() {
                d.settings.audio = on.then(|| AudioSettings {
                    codec: audio_codecs(d.settings.container)[0],
                    bitrate: None,
                    sample_rate: None,
                    tracks: Vec::new(),
                    loudness: None,
                });
                fit_codecs(&mut d.settings);
            }
        });
        let container = d.settings.container;
        let Some(a) = &mut d.settings.audio else {
            return;
        };
        crate::controls::dialog::row(ui, "Codec", |ui| {
            egui::ComboBox::from_id_salt("export-acodec")
                .selected_text(audio_codec_name(a.codec))
                .show_ui(ui, |ui| {
                    for c in audio_codecs(container) {
                        let why = why_audio(can, *c);
                        if choice(ui, &mut a.codec, *c, audio_codec_name(*c).to_string(), why)
                            .changed()
                        {
                            a.bitrate = lossy(a.codec).then_some(usual_bitrate(a.codec));
                            fit_rate(a);
                        }
                    }
                });
        });
        if lossy(a.codec) {
            crate::controls::dialog::row(ui, "Bit Rate", |ui| {
                let mut kbps = a.bitrate.unwrap_or(usual_bitrate(a.codec)) / 1000;
                let (low, high) = bit_rates(a.codec).into_inner();
                if ui
                    .add(
                        Number::new(&mut kbps)
                            .range(low / 1000..=high / 1000)
                            .suffix(" kb/s"),
                    )
                    .changed()
                {
                    a.bitrate = Some(kbps * 1000);
                }
            });
        }
        crate::controls::dialog::row(ui, "Sample Rate", |ui| {
            if let Some(&[only]) = a.codec.rates()
                && a.sample_rate.is_none_or(|r| r == only)
            {
                ui.add_enabled_ui(false, |ui| {
                    egui::ComboBox::from_id_salt("export-rate")
                        .selected_text(format!("{only} Hz"))
                        .show_ui(ui, |_| {});
                });
                let mut codec = audio_codec_name(a.codec).to_string();
                if let Some(first) = codec.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                let khz = f64::from(only) / 1000.0;
                crate::controls::dialog::why(ui, format!("{codec} exports at {khz} kHz"));
                return;
            }
            egui::ComboBox::from_id_salt("export-rate")
                .selected_text(
                    a.sample_rate
                        .map_or(format!("{} Hz", audio.0), |r| format!("{r} Hz")),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut a.sample_rate,
                        None,
                        format!("project ({} Hz)", audio.0),
                    );
                    let rates = a.codec.rates().unwrap_or(&[44_100, 48_000, 96_000]);
                    for &r in rates {
                        ui.selectable_value(&mut a.sample_rate, Some(r), format!("{r} Hz"));
                    }
                });
        });
        let loudness_on = a.loudness.is_some();
        let mut tracks = a.tracks().into_owned();
        let before = tracks.clone();
        let (mut add, mut cut) = (None, None);
        let many = tracks.len() > 1;
        for (i, t) in tracks.iter_mut().enumerate() {
            crate::controls::dialog::row(ui, &format!("Output Track {}", i + 1), |ui| {
                output_track(ui, i, t, audio.1);
                if loudness_on || !t.normalize {
                    ui.add_enabled(
                        loudness_on,
                        egui::Checkbox::new(&mut t.normalize, "Normalize"),
                    );
                }
                let more = egui::Button::new(egui_phosphor::regular::PLUS);
                if ui.add_enabled(!container.audio_only(), more).clicked() {
                    add = Some(i + 1);
                }
                let fewer = egui::Button::new(egui_phosphor::regular::MINUS);
                if ui.add_enabled(many, fewer).clicked() {
                    cut = Some(i);
                }
            });
        }
        if let Some(i) = add {
            tracks.insert(i, vidcut_project::export::OutputTrack::first());
        }
        if let Some(i) = cut {
            tracks.remove(i);
        }
        if tracks != before {
            a.tracks = match tracks == [vidcut_project::export::OutputTrack::first()] {
                true => Vec::new(),
                false => tracks,
            };
        }
        crate::controls::dialog::row(ui, "Loudness", |ui| {
            let mut on = a.loudness.is_some();
            if ui.checkbox(&mut on, "Normalize to").changed() {
                a.loudness = on.then_some(-14.0);
            }
            if let Some(target) = &mut a.loudness {
                ui.add(
                    Number::new(target)
                        .range(vidcut_project::loudness::LOUDNESS)
                        .speed(0.1)
                        .suffix(" LUFS"),
                );
            }
        });
    });
}

pub(crate) const CLIP_NAME: &str = "{source}";

fn single_name_rows(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::row(ui, "Filename Uses", |ui| {
        crate::controls::dialog::switch(ui, |ui| {
            ui.selectable_value(&mut d.timeline_name, false, "Custom Name");
            ui.selectable_value(&mut d.timeline_name, true, "Timeline Name");
        })
    });
    if !d.timeline_name {
        crate::controls::dialog::row(ui, "Custom Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0))
        });
    }
    crate::controls::dialog::row(ui, "File Suffix", |ui| {
        ui.add(egui::TextEdit::singleline(&mut d.suffix).desired_width(220.0))
    });
    crate::controls::dialog::row(ui, "File Subfolder", |ui| {
        ui.add(egui::TextEdit::singleline(&mut d.subfolder).desired_width(220.0))
    });
}

fn single_timecode_rows(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::row(ui, "Render Without Timecode", |ui| {
        ui.add(egui::Checkbox::without_text(&mut d.no_timecode))
    });
    crate::controls::dialog::row(ui, "Start Timeline Timecode At", |ui| {
        ui.add(egui::Checkbox::without_text(&mut d.start_tc_on));
        ui.add_enabled(
            d.start_tc_on,
            egui::TextEdit::singleline(&mut d.start_tc)
                .hint_text("01:00:00:00")
                .desired_width(120.0),
        );
    });
}

fn clip_name_rows(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::row(ui, "Filename Uses", |ui| {
        crate::controls::dialog::switch(ui, |ui| {
            ui.selectable_value(&mut d.source_names, false, "Custom Name");
            ui.selectable_value(&mut d.source_names, true, "Source Name");
        })
    });
    if !d.source_names {
        crate::controls::dialog::row(ui, "Custom Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut d.template).desired_width(220.0))
        });
        crate::controls::dialog::row(ui, "File Suffix", |ui| {
            ui.add(egui::TextEdit::singleline(&mut d.suffix).desired_width(220.0))
        });
    }
    crate::controls::dialog::row(ui, "Unique Names", |ui| {
        let mut on = d.unique.is_some();
        if ui.add(egui::Checkbox::without_text(&mut on)).changed() {
            d.unique = on.then_some(UniqueAs::Prefix);
        }
    });
    if let Some(how) = &mut d.unique {
        crate::controls::dialog::row(ui, "Unique Name As", |ui| {
            crate::controls::dialog::switch(ui, |ui| {
                ui.selectable_value(how, UniqueAs::Prefix, "Prefix");
                ui.selectable_value(how, UniqueAs::Suffix, "Suffix");
            })
        });
    }
    if !d.source_names {
        crate::controls::dialog::row(ui, "Source Frame Count", |ui| {
            ui.add(egui::Checkbox::without_text(&mut d.frame_count))
        });
    }
    crate::controls::dialog::row(ui, "File Subfolder", |ui| {
        ui.add(egui::TextEdit::singleline(&mut d.subfolder).desired_width(220.0))
    });
}

fn clip_folder_rows(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::row(ui, "Separate Folders", |ui| {
        let free = !d.commercial;
        ui.add_enabled(free, egui::Checkbox::without_text(&mut d.separate_folders))
    });
    crate::controls::dialog::row(ui, "Use Commercial Workflow", |ui| {
        ui.add(egui::Checkbox::without_text(&mut d.commercial))
    });
    if d.commercial {
        crate::controls::dialog::row(ui, "Alternative Pass Offset", |ui| {
            let edit = egui::TextEdit::singleline(&mut d.alt_offset);
            ui.add(edit.hint_text("00:00:00:00").desired_width(120.0))
        });
        crate::controls::dialog::row(ui, "Place Reels in Separate Folders", |ui| {
            ui.add(egui::Checkbox::without_text(&mut d.reel_folders))
        });
        crate::controls::dialog::row(ui, "Place Clips in Separate Folders", |ui| {
            ui.add(egui::Checkbox::without_text(&mut d.clip_folders))
        });
        crate::controls::dialog::row(ui, "Use Version Name for Folders", |ui| {
            ui.add(egui::Checkbox::without_text(&mut d.version_folders))
        });
    }
    crate::controls::dialog::row(ui, "Source Folder Levels", |ui| {
        ui.add(Number::new(&mut d.source_levels).range(0..=99))
    });
    if d.source_levels > 0 {
        crate::controls::dialog::row(ui, "Count Levels", |ui| {
            crate::controls::dialog::switch(ui, |ui| {
                ui.selectable_value(&mut d.levels_from, LevelsFrom::Head, "After Head");
                ui.selectable_value(&mut d.levels_from, LevelsFrom::Tail, "From Tail");
            })
        });
    }
    let mut preview = d
        .sample_source
        .as_deref()
        .and_then(|s| {
            vidcut_project::export::names::preserved_path_preview(s, d.source_levels, d.levels_from)
        })
        .unwrap_or_default();
    crate::controls::dialog::row(ui, "Preserved Path", |ui| {
        ui.add_enabled(
            false,
            egui::TextEdit::singleline(&mut preview).desired_width(220.0),
        )
    });
}

pub(crate) fn file_tab(ui: &mut egui::Ui, d: &mut Render) {
    crate::controls::dialog::form(ui, "export-file", |ui| {
        if d.per_clip {
            clip_name_rows(ui, d);
        } else {
            single_name_rows(ui, d);
        }
        let per_clip = d.per_clip;
        if let Some(v) = d
            .settings
            .video
            .as_mut()
            .filter(|v| per_clip || v.image_bits().is_some())
        {
            use vidcut_project::export::{FILENAME_DIGIT_COUNTS, FILENAME_DIGITS};
            crate::controls::dialog::row(ui, "Filename Digits", |ui| {
                let mut digits = v.filename_digits.unwrap_or(FILENAME_DIGITS);
                if ui
                    .add(Number::new(&mut digits).range(FILENAME_DIGIT_COUNTS))
                    .changed()
                {
                    v.filename_digits = Some(digits);
                }
            });
        }
        if let Some(v) = d
            .settings
            .video
            .as_mut()
            .filter(|v| v.image_bits().is_some())
        {
            crate::controls::dialog::row(ui, "First Frame", |ui| {
                let mut own = v.first_frame.is_some();
                if ui.add(egui::Checkbox::without_text(&mut own)).changed() {
                    v.first_frame = own.then_some(1);
                }
                if let Some(first) = &mut v.first_frame {
                    ui.add(Number::new(first));
                }
            });
        }
        if !d.per_clip {
            single_timecode_rows(ui, d);
        }
        crate::controls::dialog::row(ui, "Replace Files", |ui| {
            ui.add(egui::Checkbox::without_text(&mut d.overwrite))
        });
        if d.per_clip {
            clip_folder_rows(ui, d);
        }
        crate::controls::dialog::row(ui, "Render Speed", |ui| {
            render_speed(ui, &mut d.settings.render_speed)
        });
    });
}

const RENDER_SPEEDS: [u32; 8] = [1, 2, 5, 10, 25, 50, 75, 100];

fn render_speed(ui: &mut egui::Ui, speed: &mut Option<std::num::NonZeroU32>) {
    let label =
        |s: Option<std::num::NonZeroU32>| s.map_or("Maximum".into(), |n| format!("{n} fps"));
    egui::ComboBox::from_id_salt("export-render-speed")
        .selected_text(label(*speed))
        .show_ui(ui, |ui| {
            let fixed = RENDER_SPEEDS.into_iter().map(std::num::NonZeroU32::new);
            for s in fixed.filter(Option::is_some).chain([None]) {
                ui.selectable_value(speed, s, label(s));
            }
        });
}

pub(crate) fn subtitle_settings(
    ui: &mut egui::Ui,
    d: &mut Render,
    tracks: &[(SubtitleTrackRef, String, bool)],
    has_nested: bool,
) {
    if tracks.is_empty() && !has_nested {
        return;
    }
    egui::CollapsingHeader::new("Subtitle Settings")
        .id_salt("export-subtitle-settings")
        .default_open(d.subtitles.is_some())
        .show_unindented(ui, |ui| subtitles_form(ui, d, tracks, has_nested));
}

pub(crate) fn plan_and_command(ui: &mut egui::Ui, d: &mut Render, project: Option<&Path>) {
    if let Some(set) = plan_view(ui, d) {
        keep_hdr(d, &set);
    }
    let Some(project) = project else {
        return;
    };
    let Ok(params) = d.try_params() else {
        return;
    };
    let cmd = command(project, &params);
    egui::CollapsingHeader::new("Command")
        .id_salt("export-command")
        .default_open(false)
        .show_unindented(ui, |ui| {
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(cmd.clone());
            }
            ui.add(egui::Label::new(RichText::new(&cmd).monospace().small()).wrap());
        });
}

impl ExportUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        Some(match panel {
            GuiPanel::QuickExport => self.quick_open(),
            GuiPanel::Jobs => self.show_jobs,
            GuiPanel::MediaStorage => self.media_storage.is_some(),
            _ => return None,
        })
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::QuickExport => self.close_quick(),
            GuiPanel::Jobs => self.show_jobs = false,
            GuiPanel::MediaStorage => self.media_storage = None,
            _ => return false,
        }
        true
    }

    pub(crate) fn open_jobs(&mut self) {
        self.show_jobs = true;
    }

    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        match change {
            GuiChange::JobDetails(on) => self.job_details = on,
            GuiChange::ShowAllProjects(on) => {
                self.show_all_projects = on;
                self.refresh_wanted |= on;
            }
            GuiChange::ReviewBeforeUpload(on) => self.review_before_upload = on,
            GuiChange::RefreshQueue => self.refresh_wanted = true,
            GuiChange::Clips(on) => self.hide_clips = !on,
            GuiChange::ClipLabel(label) => self.clip_label = label,
            other => return Some(other),
        }
        None
    }

    pub(crate) fn state(&self, s: &mut GuiState) {
        s.jobs = self.selected.clone();
        s.job_details = self.job_details;
        s.show_all_projects = self.show_all_projects;
        s.review_before_upload = self.review_before_upload;
        s.pending_review = (self.pending_review.iter())
            .map(|r| crate::bridge::PendingReview {
                job: r.job,
                title: r.title.clone(),
                outputs: r.outputs.clone(),
            })
            .collect();
        s.media_storage = (self.media_storage.as_ref())
            .map(|m| m.selected.clone().unwrap_or_else(|| m.folder.clone()));
        s.clips = !self.hide_clips;
        s.clip_label = self.clip_label;
        s.edit_job = self.editing;
    }

    pub(crate) fn clips_hidden(&self) -> bool {
        self.hide_clips
    }

    pub(crate) fn hide_clips(&mut self, hide: bool) {
        self.hide_clips = hide;
    }

    pub(crate) fn leave_page(&mut self) {
        self.edit_wanted = None;
        self.filter_asked = None;
    }

    pub(crate) fn confirm_quit(&mut self) {
        self.quit_confirmed = true;
    }
}

impl crate::panels::export::ExportUi {
    pub(crate) fn open_media_storage(&mut self, folder: PathBuf, selected: Option<PathBuf>) {
        self.media_storage = Some(MediaStorage::open(folder, selected));
    }

    pub(crate) fn approve_review(
        &mut self,
        job: Option<RenderJobId>,
    ) -> std::result::Result<(), String> {
        approve_pending_reviews(&mut self.pending_review, job)
    }

    pub(crate) fn show_import_warnings(&mut self, name: String, warnings: Vec<String>) {
        self.warnings = Some((name, warnings));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn an_audio_only_file_keeps_the_first_output_track() {
        let mut s: vidcut_project::export::ExportSettings = serde_json::from_value(json!({
            "container": "wav",
            "audio": {"codec": "pcm_s24", "tracks": [{"bus": "B2"}, {"bus": "B3"}]},
        }))
        .unwrap();
        super::fit_codecs(&mut s);
        let tracks = s.audio.unwrap().tracks;
        assert_eq!(
            tracks.iter().map(|t| t.bus.to_string()).collect::<Vec<_>>(),
            ["B2"]
        );
    }

    #[test]
    fn a_job_bar_taller_than_it_is_wide_still_sweeps() {
        assert_eq!(super::sweep_span(10.0, 8.0), 10.0);
    }

    use super::{auto_label_of, decoded_on, detail_rows, details_text, metadata_line};
    use crate::bridge::{JobId, JobInfo};

    fn job() -> JobInfo {
        let req = vidcut_json::envelope_from_rpc("export.start", Some(r#"{"output":"out.mp4"}"#))
            .unwrap()
            .request;
        JobInfo::new(JobId::new(1), "gui", req)
    }

    fn speech(
        language: Option<&str>,
        speakers_by: Option<&str>,
    ) -> vidcut_project::export::notes::SpeechNote {
        vidcut_project::export::notes::SpeechNote {
            model: "Parakeet Ultra".into(),
            find: Default::default(),
            device: Some("CPU".into()),
            language: language.map(String::from),
            speakers_by: speakers_by.map(String::from),
        }
    }

    #[test]
    fn a_transcription_says_what_it_uses() {
        let mut j = job();
        j.details.speech = Some(speech(Some("en"), Some("moss")));
        assert_eq!(
            detail_rows(&j, None),
            [
                ("Model", "Parakeet Ultra".to_string()),
                ("Device", "CPU".to_string()),
                ("Language", "English (en)".to_string()),
                ("Speakers", "by MOSS".to_string()),
                ("Find Speech By", "Sound Level".to_string()),
            ]
        );
    }

    #[test]
    fn a_language_not_yet_known_reads_auto() {
        let mut j = job();
        j.details.speech = Some(speech(None, None));
        assert!(detail_rows(&j, None).contains(&("Language", "Auto".to_string())));
    }

    #[test]
    fn an_automatic_setting_names_what_the_plan_picked() {
        assert_eq!(auto_label_of(&[10u8], |b| Some(b.to_string())), "auto (10)");
    }

    #[test]
    fn a_job_whose_encoder_fell_back_says_why() {
        let mut j = job();
        j.details.tried.push(vidcut_project::export::notes::Tried {
            encoder: Some("h264_nvenc".into()),
            error: "no free session".into(),
        });
        assert_eq!(
            detail_rows(&j, None),
            [("Didn't open", "h264_nvenc: no free session".to_string())]
        );
    }

    #[test]
    fn copied_details_start_with_the_job() {
        assert_eq!(
            details_text(&job(), None).lines().next(),
            Some("out.mp4 (j1, running)")
        );
    }

    #[test]
    fn files_decoded_on_both_say_so() {
        let file = |gpu: Option<&str>| vidcut_project::export::notes::SourceNote {
            path: "a.mp4".into(),
            decoding: vidcut_project::export::notes::Decoding {
                gpu: gpu.map(String::from),
                ..Default::default()
            },
            went: None,
        };
        assert_eq!(
            decoded_on(&[file(Some("NVDEC")), file(None)]),
            Some("GPU and CPU decode")
        );
    }

    #[test]
    fn the_metadata_line_names_each_kind_once() {
        let file =
            |mode: vidcut_project::export::HdrMetadata, cll: u32| vidcut_commands::PlannedOutput {
                path: "out.mp4".into(),
                frames: 1,
                range: [0, 1],
                video_pieces: 1,
                audio_lanes: 0,
                color: None,
                metadata: Some(vidcut_project::export::metadata::MetadataChoice {
                    mode,
                    mastering: None,
                    light: Some(vidcut_project::model::LightLevel {
                        max_cll: cll,
                        max_fall: 400,
                    }),
                    asked: mode,
                    values: vidcut_project::export::HdrValues::Automatic,
                    why: vec![format!("MaxCLL {cll}")],
                }),
                estimated_bytes: 0,
                plan: Box::new(
                    serde_json::from_value(json!({
                        "range": [0, 1],
                        "frames": 1,
                        "name": "out",
                        "width": 1920,
                        "height": 1080,
                        "fps": "25/1",
                        "sample_rate": 48000,
                        "channels": 2,
                        "bus": 0,
                        "video": [],
                        "audio": [],
                        "strips": [],
                        "buses": [],
                        "ducking": [],
                        "colors": "sdr"
                    }))
                    .unwrap(),
                ),
                subtitle_streams: Vec::new(),
                burned_in: None,
                rounded: None,
                bypass: None,
                more: Vec::new(),
            };
        let mut none = file(vidcut_project::export::HdrMetadata::None, 0);
        if let Some(m) = &mut none.metadata {
            m.light = None;
            m.why.clear();
        }
        let outputs = [
            file(vidcut_project::export::HdrMetadata::Static, 1000),
            file(vidcut_project::export::HdrMetadata::Static, 1000),
            file(vidcut_project::export::HdrMetadata::Hdr10plus, 2000),
            none,
        ];
        let (words, why) = metadata_line(&outputs).unwrap();
        assert_eq!(
            words,
            "HDR10: MaxCLL 1000, MaxFALL 400 / HDR10: MaxCLL 2000, MaxFALL 400; HDR10+"
        );
        assert_eq!(why, "MaxCLL 1000\nMaxCLL 2000");
        assert!(metadata_line(&outputs[3..]).is_none());
    }

    #[test]
    fn render_load_job_round_trips_single_and_per_clip_file_tab_settings() {
        let preset = super::PresetInfo {
            name: "h264-master".into(),
            title: "H.264 Master".into(),
            description: String::new(),
            quick_export: true,
            family: None,
            turns: false,
            user: false,
            settings: vidcut_settings::presets::builtin_presets()
                .into_iter()
                .find(|p| p.name == "h264-master")
                .unwrap()
                .settings,
            unavailable: None,
        };
        let mut r = super::Render::new(&preset, "out".into(), "renders".into());
        r.timeline = "Reel A".into();
        let single: vidcut_project::export::ExportParams = serde_json::from_value(json!({
            "output": "renders/Reel A.mp4",
            "preset": "h264-master",
            "timeline_name": true,
            "suffix": "_v2",
            "subfolder": "sub_a/sub_b",
            "no_timecode": true,
            "start_tc": "02:00:00:00",
        }))
        .unwrap();
        r.load_job(&preset, &single, None).unwrap();
        let out = r.params();
        assert!(out.timeline_name);
        assert_eq!(out.suffix.as_deref(), Some("_v2"));
        assert_eq!(out.subfolder.as_deref(), Some("sub_a/sub_b"));
        assert!(out.no_timecode);
        assert_eq!(
            out.start_tc,
            Some(vidcut_project::time::TimeSpec::parse("02:00:00:00").unwrap())
        );

        let per_clip: vidcut_project::export::ExportParams = serde_json::from_value(json!({
            "output": "renders",
            "preset": "h264-master",
            "per_clip": true,
            "timeline_effects": true,
            "source_resolution": true,
            "commercial": true,
            "reel_folders": true,
        }))
        .unwrap();
        r.load_job(&preset, &per_clip, None).unwrap();
        let out = r.params();
        assert!(out.per_clip);
        assert!(out.timeline_effects);
        assert!(out.source_resolution);
        assert!(out.commercial);
        assert!(out.reel_folders);
    }

    #[test]
    fn render_output_sanitizes_timeline_name_and_load_job_keeps_dotted_dir() {
        let preset = super::PresetInfo {
            name: "h264-master".into(),
            title: "H.264 Master".into(),
            description: String::new(),
            quick_export: true,
            family: None,
            turns: false,
            user: false,
            settings: vidcut_settings::presets::builtin_presets()
                .into_iter()
                .find(|p| p.name == "h264-master")
                .unwrap()
                .settings,
            unavailable: None,
        };
        let mut r = super::Render::new(&preset, "out".into(), "renders".into());
        r.timeline = "Act 1/Scene:2".into();
        r.timeline_name = true;
        assert_eq!(
            r.output(),
            std::path::PathBuf::from("renders/Act 1_Scene_2.mov")
        );

        let job: vidcut_project::export::ExportParams = serde_json::from_value(json!({
            "output": "renders/v1.2",
            "preset": "h264-master",
            "timeline_name": true,
        }))
        .unwrap();
        r.load_job(&preset, &job, None).unwrap();
        assert_eq!(r.folder, "renders/v1.2");
    }

    #[test]
    fn media_storage_lists_dirs_before_files_and_selects_target() {
        let dir = std::env::temp_dir().join(format!("vidcut-media-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("z_dir")).unwrap();
        std::fs::create_dir_all(dir.join("a_dir")).unwrap();
        let target = dir.join("clip.mov");
        std::fs::write(&target, b"123456").unwrap();
        std::fs::write(dir.join("alpha.mp4"), b"12").unwrap();
        let storage = super::MediaStorage::open(dir.clone(), Some(target.clone()));
        let names: Vec<(&str, bool)> = storage
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.is_dir))
            .collect();
        assert_eq!(
            names,
            vec![
                ("a_dir", true),
                ("z_dir", true),
                ("alpha.mp4", false),
                ("clip.mov", false),
            ]
        );
        assert_eq!(storage.selected.as_deref(), Some(target.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn approve_pending_reviews_approves_one_rejects_unknown_and_clears_all() {
        let mut ids = vidcut_project::model::NextIds::first();
        let timeline = ids.alloc_timeline();
        let export: vidcut_project::export::ExportParams =
            serde_json::from_value(json!({ "output": "a.mov" })).unwrap();
        let mut queue = Vec::new();
        let mut next_job = || {
            let id = vidcut_project::model::RenderJob::next_id(&queue);
            queue.push(vidcut_project::model::RenderJob {
                id,
                name: None,
                timeline,
                export: export.clone(),
                status: None,
            });
            id
        };
        let (r1, r2, unknown) = (next_job(), next_job(), next_job());
        let mut pending = vec![
            super::ReviewJob {
                job: r1,
                title: "Job 1".into(),
                outputs: vec![std::path::PathBuf::from("a.mov")],
            },
            super::ReviewJob {
                job: r2,
                title: "Job 2".into(),
                outputs: vec![std::path::PathBuf::from("b.mov")],
            },
        ];
        assert!(super::approve_pending_reviews(&mut pending, Some(unknown)).is_err());
        assert_eq!(pending.len(), 2);
        super::approve_pending_reviews(&mut pending, Some(r1)).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].job.to_string(), "r2");
        super::approve_pending_reviews(&mut pending, None).unwrap();
        assert!(pending.is_empty());
    }

    #[test]
    fn preflight_disk_scales_faststart_and_non_faststart() {
        assert_eq!(
            super::preflight_disk(1_000_000, 1_999_999, true),
            super::DiskCheck::Low {
                needed: 2_000_000,
                free: 1_999_999,
            }
        );
        assert_eq!(
            super::preflight_disk(1_000_000, 2_000_000, true),
            super::DiskCheck::Ok
        );
        assert_eq!(
            super::preflight_disk(1_000_000, 1_149_999, false),
            super::DiskCheck::Low {
                needed: 1_150_000,
                free: 1_149_999,
            }
        );
        assert_eq!(
            super::preflight_disk(1_000_000, 1_150_000, false),
            super::DiskCheck::Ok
        );
    }

    #[test]
    fn preflight_queue_disk_adds_single_max_faststart_headroom() {
        assert_eq!(
            super::preflight_queue_disk(300_000_000, 100_000_000, 399_999_999),
            super::DiskCheck::Low {
                needed: 400_000_000,
                free: 399_999_999,
            }
        );
        assert_eq!(
            super::preflight_queue_disk(300_000_000, 100_000_000, 400_000_000),
            super::DiskCheck::Ok
        );
    }

    #[test]
    fn bitrate_and_bpp_round_trip_consistently() {
        let br = super::bitrate_from_bpp(1920, 1080, 24.0, 0.25);
        assert_eq!(br, 12_441_600);
        let bpp = super::bpp_from_bitrate(1920, 1080, 24.0, br);
        assert!((bpp - 0.25).abs() < 1e-6);
    }
}
