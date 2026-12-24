pub(crate) mod spawn;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use vidcut_base::{Error, Result};
use vidcut_bridge::{
    GuiState, JobId, JobInfo, JobKind, JobPlan, JobReport, JobState, PreviewAt, ProgressReport,
    Renderer, ReplyEvent, Selection,
};
use vidcut_commands::{
    Envelope, ExportNote, GuiStateAnswer, JobQueue, PlayerStateAnswer, Request, Response,
    TrackNames, WindowAnswer,
};
use vidcut_media::control::RenderControl;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::export::ExportParams;
use vidcut_project::image::Image;
use vidcut_project::model::{
    ClipId, Format, MediaId, RenderJobId, Settings, TimelineId, TimelineSpace, TrackDynamics,
    TrackId,
};
use vidcut_system::threads::Work;

use crate::live::render_work::{RenderCacheWork, RenderPlanWork, RenderWhole};
use crate::live::{
    HistoryPreviewWork, InFlight, JOBS_KEPT, Job, Msg, WipeKey, WipeRequest, job_answer,
};

pub(in crate::live) enum LayoutOp {
    Lock { locked: Option<bool> },
    Save { name: String, overwrite: bool },
    Load { name: String },
    Delete { name: String },
    Reset,
}

pub(in crate::live) enum GuiReply {
    State {
        wrap: fn(Box<GuiStateAnswer>) -> WindowAnswer,
        tracks: Vec<(TrackId, String)>,
    },
    Selection {
        selection: Selection,
        tracks: Vec<(TrackId, String)>,
    },
    InspectorPin,
}

pub(crate) struct CreatedProject {
    pub(in crate::live) settings: Option<Settings>,
    pub(in crate::live) path: PathBuf,
    pub(in crate::live) warnings: Vec<String>,
}

pub(crate) enum WindowWork {
    ReadFolder {
        path: PathBuf,
        tx: Sender<vidcut_bridge::FolderRuns>,
        wake: vidcut_bridge::Wake,
    },
    ScanDropped {
        paths: Vec<PathBuf>,
        tx: Sender<vidcut_bridge::DroppedScan>,
        wake: vidcut_bridge::Wake,
    },
    OtioFile {
        path: PathBuf,
        tx: Sender<vidcut_base::Result<vidcut_bridge::OtioFile>>,
        wake: vidcut_bridge::Wake,
    },
    StillPicture {
        path: PathBuf,
        height: u32,
        tx: Sender<Option<Image>>,
        wake: vidcut_bridge::Wake,
    },
    TitlePicture {
        fonts: vidcut_bridge::Fonts,
        title: Box<vidcut_project::model::Title>,
        size: (u32, u32),
        timeline: u32,
        tx: Sender<Option<vidcut_project::letters::Sprite>>,
        wake: vidcut_bridge::Wake,
    },
    RevealFile(PathBuf),
    OpenFile(PathBuf),
}

pub(in crate::live) enum JobWork {
    Export {
        project: Box<Project>,
        project_path: PathBuf,
        params: Box<ExportParams>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    MaskRetrack {
        project: Box<Project>,
        looks: Vec<vidcut_edit::editor::TrackNeed>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
    },
    Need {
        need: Box<vidcut_edit::editor::Need>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    Voiceover {
        take: Box<vidcut_edit::editor::VoiceoverTake>,
        control: Option<Arc<crate::voiceover::Control>>,
        plays: bool,
    },
    EditNeed {
        need: Box<vidcut_edit::editor::Need>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    UnpackOtioz {
        project_path: PathBuf,
        request: Box<Request>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    GalleryGrab {
        project: Box<Project>,
        project_path: PathBuf,
        looks: Vec<vidcut_project::measure::PlanSpec>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
    },
    CreateFromOtio {
        target: PathBuf,
        source: PathBuf,
        format: Box<Format>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
        dry_run: bool,
    },
    Projectless {
        envelope: Box<Envelope>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
        load_error: Option<Error>,
    },
    ProjectTask {
        project: Box<Project>,
        path: PathBuf,
        envelope: Box<Envelope>,
        work: Work,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
        load_error: Option<Error>,
    },
    RenderQueueItem {
        picked: Box<crate::queue::Picked>,
        project_path: PathBuf,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    GalleryExport {
        project: Box<Project>,
        path: PathBuf,
        envelope: Box<Envelope>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        caches: Arc<crate::caches::EngineCaches>,
    },
    CacheRender {
        project: Box<Project>,
        path: PathBuf,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
        upscale: bool,
        dry_run: bool,
    },
    SaveDynamicsPreset {
        name: String,
        current: Box<TrackDynamics>,
        overwrite: bool,
        dry_run: bool,
    },
    WriteScreenshot {
        out: PathBuf,
        image: Result<Image>,
        rev: u64,
        state: Box<PlayerStateAnswer>,
        track_names: TrackNames,
    },
    AwaitGui(Receiver<std::result::Result<GuiState, String>>),
    Layout {
        renderer: Arc<dyn Renderer>,
        op: LayoutOp,
    },
    Masks {
        project: Box<Project>,
        clicks: Vec<vidcut_edit::editor::MaskNeed>,
        tracks: Vec<vidcut_edit::editor::TrackNeed>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
    },
    Ducking {
        measured: Vec<Unmeasured>,
        wanted: Vec<(Unmeasured, vidcut_project::model::Media)>,
        prefs: Arc<vidcut_settings::preferences::Preferences>,
    },
    Colors(Arc<Project>),
    HistoryCompact(Arc<vidcut_storage::Store>),
    WindowWork(WindowWork),
    HistoryPreview(Box<HistoryPreviewWork>),
    Thumbnails {
        media: Box<vidcut_project::model::Media>,
        lut: Option<PathBuf>,
        look: String,
        wanted: String,
        gpu_decoding: crate::system::GpuDecoding,
        caches: vidcut_render::Caches,
    },
    Waveforms {
        media: MediaId,
        path: PathBuf,
        streams: usize,
        channels: u16,
        origin: vidcut_project::fingerprint::Origin,
        key: String,
        wanted: String,
    },
    RenderPlan(Box<RenderPlanWork>),
    RenderIndex {
        dir: PathBuf,
    },
    RenderCache(Box<RenderCacheWork>),
    Wipe {
        req: Box<WipeRequest>,
        gpu_decoding: crate::system::GpuDecoding,
    },
}

pub(crate) enum JobOutcome {
    Export {
        result: Result<Response>,
        rendered_clips: Vec<ClipId>,
    },
    MaskRetrack(Result<()>),
    Need(Result<crate::env::NeedValue>),
    EditNeed(Result<crate::env::NeedValue>),
    Measured(Result<crate::env::Handed>),
    CreatedFromOtio {
        dry_run: bool,
        result: Result<CreatedProject>,
    },
    Task(Result<Response>),
    RenderQueueItem {
        job: RenderJobId,
        status: vidcut_project::model::RenderStatus,
        rendered_clips: Vec<ClipId>,
        error: Option<Error>,
    },
    GuiState(Box<Result<GuiState>>),
    Layout {
        result: Result<Response>,
        persist: Option<(Option<bool>, Option<String>)>,
        update: Option<(Option<bool>, Option<String>)>,
    },
    Masks {
        failed: Vec<String>,
        error: Option<String>,
    },
    Ducking {
        measured: Vec<Unmeasured>,
        kept: Vec<(
            crate::env::MeasureKey,
            vidcut_plan::render::ducking::Measured,
        )>,
        failed: Option<String>,
        failed_ids: Vec<Unmeasured>,
    },
    Colors {
        project: Arc<Project>,
        colors: TimelineSpace,
    },
    HistoryCompact,
    WindowWork,
    HistoryPreview {
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
        past: Box<vidcut_edit::past::Past>,
    },
    Thumbs {
        media: MediaId,
        wanted: String,
        result: std::result::Result<bool, String>,
    },
    Waveform {
        media: MediaId,
        wanted: String,
        result: std::result::Result<Box<vidcut_project::waveform::Waveform>, String>,
    },
    RenderPlan {
        edits: u64,
        whole: Option<Box<RenderWhole>>,
        cache: Box<vidcut_plan::render_cache::Cache>,
    },
    RenderIndex(Box<vidcut_plan::render_cache::Index>),
    RenderCache {
        done: bool,
        error: Option<String>,
    },
    Wipe {
        key: WipeKey,
        result: Result<(u32, u32, Vec<f32>)>,
    },
    Failed {
        target: crate::live::FailedJob,
        error: Error,
    },
}

pub(in crate::live) enum WaitingJob {
    Export {
        job: Box<Job>,
        background: bool,
    },
    MaskRetrack {
        job: Box<Job>,
        envelope: Box<Envelope>,
        project: Option<(PathBuf, u64)>,
    },
    Need(Box<InFlight>),
    EditNeed(Box<InFlight>),
    Measure {
        job: Box<Job>,
        envelope: Box<Envelope>,
        project: Option<(PathBuf, u64)>,
        playhead: Option<i64>,
    },
    CreateFromOtio {
        job: Box<Job>,
        rev: u64,
    },
    Task {
        job: Box<Job>,
        rev: u64,
    },
    GuiChange {
        job: Box<Job>,
        rev: u64,
        reply: GuiReply,
    },
    Layout {
        job: Box<Job>,
        rev: u64,
    },
    RenderQueueHeadless {
        job: Box<Job>,
        project_path: PathBuf,
        rev: u64,
        remaining: VecDeque<crate::queue::Picked>,
        skipped: Vec<RenderJobId>,
        rendered: Vec<vidcut_commands::RenderedJob>,
        failed: Option<Error>,
    },
}

impl WaitingJob {
    fn into_job(self) -> Option<Job> {
        match self {
            Self::Export { job, .. }
            | Self::MaskRetrack { job, .. }
            | Self::Measure { job, .. }
            | Self::CreateFromOtio { job, .. }
            | Self::Task { job, .. }
            | Self::GuiChange { job, .. }
            | Self::Layout { job, .. }
            | Self::RenderQueueHeadless { job, .. } => Some(*job),
            Self::Need(inflight) | Self::EditNeed(inflight) => inflight.job,
        }
    }

    fn command(&self) -> String {
        match self {
            Self::Export { job, .. }
            | Self::MaskRetrack { job, .. }
            | Self::Measure { job, .. }
            | Self::CreateFromOtio { job, .. }
            | Self::Task { job, .. }
            | Self::GuiChange { job, .. }
            | Self::Layout { job, .. }
            | Self::RenderQueueHeadless { job, .. } => job.request.method(),
            Self::Need(inflight) | Self::EditNeed(inflight) => inflight.envelope.request.method(),
        }
    }
}

impl JobWork {
    fn default_part(&self) -> &'static str {
        match self {
            Self::Export { .. }
            | Self::GalleryGrab { .. }
            | Self::RenderQueueItem { .. }
            | Self::GalleryExport { .. }
            | Self::CacheRender { .. }
            | Self::WriteScreenshot { .. }
            | Self::Voiceover { .. }
            | Self::RenderCache(_) => "export",
            Self::MaskRetrack { .. } | Self::Masks { .. } | Self::Ducking { .. } => "analysis",
            Self::Need { need, .. } | Self::EditNeed { need, .. } => {
                crate::live::helpers::need_part(need)
            }
            Self::UnpackOtioz { .. } | Self::CreateFromOtio { .. } => "interop",
            Self::Projectless { .. } | Self::ProjectTask { .. } => "engine",
            Self::SaveDynamicsPreset { .. }
            | Self::HistoryCompact(_)
            | Self::WindowWork(_)
            | Self::HistoryPreview(_)
            | Self::RenderIndex { .. } => "storage",
            Self::AwaitGui(_) | Self::Layout { .. } => "window",
            Self::Colors(_) | Self::RenderPlan(_) => "plan",
            Self::Thumbnails { .. } | Self::Waveforms { .. } => "media",
            Self::Wipe { req, .. } => match req.as_ref() {
                WipeRequest::Still { .. } => "media",
                WipeRequest::Frame { .. } => "export",
            },
        }
    }
}

impl JobOutcome {
    fn error_message(&self) -> Option<&str> {
        match self {
            Self::Export { result: Err(e), .. }
            | Self::MaskRetrack(Err(e))
            | Self::Need(Err(e))
            | Self::EditNeed(Err(e))
            | Self::Measured(Err(e))
            | Self::CreatedFromOtio { result: Err(e), .. }
            | Self::Task(Err(e))
            | Self::RenderQueueItem { error: Some(e), .. }
            | Self::Layout { result: Err(e), .. }
            | Self::HistoryPreview { result: Err(e), .. }
            | Self::Wipe { result: Err(e), .. }
            | Self::Failed { error: e, .. } => Some(e.message.as_str()),
            Self::GuiState(res) => res.as_ref().as_ref().err().map(|e| e.message.as_str()),
            Self::Need(Ok(v)) | Self::EditNeed(Ok(v)) => v.error_message(),
            Self::Masks { error: Some(e), .. }
            | Self::Ducking {
                failed: Some(e), ..
            }
            | Self::Thumbs { result: Err(e), .. }
            | Self::Waveform { result: Err(e), .. }
            | Self::RenderCache { error: Some(e), .. } => Some(e.as_str()),
            _ => None,
        }
    }
}

struct JobMeta {
    kind: JobKind,
    listed: bool,
    part: &'static str,
    command: Option<String>,
    owner: Option<&'static str>,
    title: String,
    started: std::time::Instant,
}

pub(in crate::live) struct StartJob {
    pub(in crate::live) kind: JobKind,
    pub(in crate::live) title: Option<String>,
    pub(in crate::live) origin: &'static str,
    pub(in crate::live) command: Option<String>,
    pub(in crate::live) owner: Option<&'static str>,
    pub(in crate::live) request: Option<Request>,
    pub(in crate::live) render: Option<RenderJobId>,
    pub(in crate::live) timeline: Option<TimelineId>,
    pub(in crate::live) project_path: Option<PathBuf>,
    pub(in crate::live) notes: Vec<ExportNote>,
    pub(in crate::live) cancel: Arc<AtomicBool>,
    pub(in crate::live) progress_tx: Option<Sender<ReplyEvent>>,
    pub(in crate::live) track_hearing: bool,
    pub(in crate::live) work: JobWork,
    pub(in crate::live) waiting: Option<WaitingJob>,
}

pub(in crate::live) struct StartedJob {
    pub(in crate::live) id: JobId,
    pub(in crate::live) hearing_started: bool,
}

pub(in crate::live) struct JobsSnapshot {
    pub(in crate::live) jobs: Arc<Vec<JobInfo>>,
}

pub(in crate::live) struct EndedSummary {
    pub(in crate::live) kind: JobKind,
    pub(in crate::live) origin: &'static str,
    pub(in crate::live) render: Option<RenderJobId>,
    pub(in crate::live) output: Option<PathBuf>,
    pub(in crate::live) elapsed: f64,
}

pub(in crate::live) struct EndedJob {
    pub(in crate::live) next_turn: Option<JobId>,
    pub(in crate::live) hearing_ended: bool,
    pub(in crate::live) summary: Option<EndedSummary>,
}

pub(in crate::live) struct RewindTarget {
    pub(in crate::live) project_path: PathBuf,
    pub(in crate::live) timeline: Option<TimelineId>,
}

#[derive(Clone)]
pub(in crate::live) struct ExportControl {
    render: Arc<RenderControl>,
    rewind_tx: Sender<Project>,
    project_path: PathBuf,
    timeline: Option<TimelineId>,
}

impl ExportControl {
    pub(in crate::live) fn new(
        cancel: Arc<AtomicBool>,
        project_path: PathBuf,
        timeline: Option<TimelineId>,
    ) -> (Self, Receiver<Project>) {
        let (rewind_tx, rewind_rx) = channel();
        (
            Self {
                render: RenderControl::new(cancel),
                rewind_tx,
                project_path,
                timeline,
            },
            rewind_rx,
        )
    }

    pub(in crate::live) fn render(&self) -> Arc<RenderControl> {
        self.render.clone()
    }
}

struct JobControl {
    cancel: Arc<AtomicBool>,
    export: Option<ExportControl>,
}

impl JobControl {
    fn simple(cancel: Arc<AtomicBool>) -> Self {
        Self {
            cancel,
            export: None,
        }
    }

    fn with_export(cancel: Arc<AtomicBool>, export: ExportControl) -> Self {
        Self {
            cancel,
            export: Some(export),
        }
    }

    fn cancel(&self) {
        if let Some(e) = &self.export {
            e.render.cancel();
        } else {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Debug)]
struct Turns {
    limit: usize,
    active: Vec<JobId>,
    waiting: Vec<(JobId, bool)>,
}

impl Default for Turns {
    fn default() -> Self {
        Self::with_limit(1)
    }
}

impl Turns {
    fn with_limit(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            active: Vec::new(),
            waiting: Vec::new(),
        }
    }

    fn ask(&mut self, id: JobId, export: bool) -> bool {
        if self.active.len() < self.limit {
            self.active.push(id);
            return true;
        }
        let at = match export {
            true => self.waiting.iter().position(|(_, e)| !e),
            false => None,
        };
        let at = at.unwrap_or(self.waiting.len());
        self.waiting.insert(at, (id, export));
        false
    }

    fn ended(&mut self, id: JobId) -> Option<JobId> {
        self.waiting.retain(|(w, _)| *w != id);
        let pos = self.active.iter().position(|a| *a == id)?;
        self.active.remove(pos);
        if self.waiting.is_empty() || self.active.len() >= self.limit {
            return None;
        }
        let next = self.waiting.remove(0).0;
        self.active.push(next);
        Some(next)
    }

    fn clear_waiting(&mut self) {
        self.waiting.clear();
    }
}

struct QueuedStart {
    kind: JobKind,
    work: JobWork,
    cancel: Arc<AtomicBool>,
}

pub(in crate::live) struct JobsOwner {
    jobs: Arc<Vec<JobInfo>>,
    job_controls: HashMap<JobId, JobControl>,
    turns: Turns,
    layout_turns: Turns,
    media_turns: Turns,
    queued_work: HashMap<JobId, QueuedStart>,
    gates: HashMap<JobId, Sender<()>>,
    layout_gates: HashMap<JobId, Sender<()>>,
    waiting: HashMap<JobId, WaitingJob>,
    active_meta: HashMap<JobId, JobMeta>,
    next_job: u64,
    next_hidden: u64,
    hearing: usize,
    after_tracks: Vec<(JobId, Envelope, Job)>,
}

impl JobsOwner {
    pub(in crate::live) fn new() -> Self {
        Self {
            jobs: Arc::new(Vec::new()),
            job_controls: HashMap::new(),
            turns: Turns::default(),
            layout_turns: Turns::default(),
            media_turns: Turns::with_limit(2),
            queued_work: HashMap::new(),
            gates: HashMap::new(),
            layout_gates: HashMap::new(),
            waiting: HashMap::new(),
            active_meta: HashMap::new(),
            next_job: 1,
            next_hidden: 1u64 << 62,
            hearing: 0,
            after_tracks: Vec::new(),
        }
    }

    fn next_id(&mut self) -> JobId {
        let id = JobId::new(self.next_job);
        self.next_job += 1;
        id
    }

    fn next_hidden_id(&mut self) -> JobId {
        let id = JobId::new(self.next_hidden);
        self.next_hidden += 1;
        id
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(in crate::live) fn is_hearing(&self) -> bool {
        self.hearing > 0
    }

    fn begin_hearing(&mut self) {
        self.hearing += 1;
    }

    pub(in crate::live) fn start(&mut self, spec: StartJob, tx: &Sender<Msg>) -> StartedJob {
        let rules = spec.kind.rules();
        let hearing_started = spec.track_hearing && spec.kind.hears();
        if hearing_started {
            self.begin_hearing();
        }
        let id = if rules.listed {
            self.next_id()
        } else {
            self.next_hidden_id()
        };
        let (export_ctrl, rewind_rx) = match spec.kind {
            JobKind::Export => {
                let (ctrl, rx) = ExportControl::new(
                    spec.cancel.clone(),
                    spec.project_path.clone().unwrap_or_default(),
                    spec.timeline,
                );
                (Some(ctrl), Some(rx))
            }
            _ => (None, None),
        };
        let command = spec
            .command
            .or_else(|| spec.waiting.as_ref().map(WaitingJob::command))
            .or_else(|| spec.request.as_ref().map(Request::method));
        let title = if rules.listed {
            let request = spec.request.expect("listed job requires request");
            let mut info = match spec.kind {
                JobKind::Export => JobInfo::new(id, spec.origin, request),
                kind => JobInfo::task(
                    id,
                    kind,
                    spec.origin,
                    request,
                    spec.title.unwrap_or_default(),
                ),
            };
            info.render = spec.render;
            info.timeline = spec.timeline;
            info.project_path = spec.project_path;
            info.notes = spec.notes;
            let title = info.title.clone();
            self.push_info(info);
            title
        } else {
            spec.title.unwrap_or_default()
        };
        if rules.cancellable {
            let control = match &export_ctrl {
                Some(exp) => JobControl::with_export(spec.cancel.clone(), exp.clone()),
                None => JobControl::simple(spec.cancel.clone()),
            };
            self.job_controls.insert(id, control);
        }
        let part = spec.work.default_part();
        self.active_meta.insert(
            id,
            JobMeta {
                kind: spec.kind,
                listed: rules.listed,
                part,
                command,
                owner: spec.owner,
                title: title.clone(),
                started: std::time::Instant::now(),
            },
        );
        let gate = match rules.queue {
            JobQueue::Main { export_priority } => {
                Some(self.take_turn(id, export_priority, &title, spec.progress_tx.as_ref()))
            }
            JobQueue::Layout => Some(self.take_layout_turn(id)),
            JobQueue::MediaPool => {
                if !self.media_turns.ask(id, false) {
                    self.queued_work.insert(
                        id,
                        QueuedStart {
                            kind: spec.kind,
                            work: spec.work,
                            cancel: spec.cancel,
                        },
                    );
                    if let Some(waiting) = spec.waiting {
                        self.waiting.insert(id, waiting);
                    }
                    return StartedJob {
                        id,
                        hearing_started,
                    };
                }
                None
            }
            JobQueue::Immediate => None,
        };
        if let Some(waiting) = spec.waiting {
            self.waiting.insert(id, waiting);
        }
        spawn::start_work(
            id,
            spec.kind,
            spec.work,
            spec.cancel,
            export_ctrl.as_ref().map(ExportControl::render),
            rewind_rx,
            spec.progress_tx,
            gate,
            tx.clone(),
        );
        StartedJob {
            id,
            hearing_started,
        }
    }

    pub(in crate::live) fn start_unlisted(
        &mut self,
        kind: JobKind,
        cancel: Arc<AtomicBool>,
        progress_tx: Option<Sender<ReplyEvent>>,
        work: JobWork,
        waiting: WaitingJob,
        tx: &Sender<Msg>,
    ) -> JobId {
        self.start(
            StartJob {
                kind,
                title: None,
                origin: "",
                command: None,
                owner: None,
                request: None,
                render: None,
                timeline: None,
                project_path: None,
                notes: Vec::new(),
                cancel,
                progress_tx,
                track_hearing: false,
                work,
                waiting: Some(waiting),
            },
            tx,
        )
        .id
    }

    pub(in crate::live) fn start_background(
        &mut self,
        kind: JobKind,
        owner: &'static str,
        work: JobWork,
        tx: &Sender<Msg>,
    ) -> JobId {
        self.start(
            StartJob {
                kind,
                title: None,
                origin: "",
                command: None,
                owner: Some(owner),
                request: None,
                render: None,
                timeline: None,
                project_path: None,
                notes: Vec::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                progress_tx: None,
                track_hearing: false,
                work,
                waiting: None,
            },
            tx,
        )
        .id
    }

    pub(in crate::live) fn log_ended(
        &mut self,
        id: JobId,
        outcome: &JobOutcome,
        pieces: &[vidcut_log::Piece],
    ) {
        let Some(meta) = self.active_meta.remove(&id) else {
            return;
        };
        let mut unique: Vec<&'static str> = Vec::new();
        for p in pieces {
            if !unique.contains(&p.part) {
                unique.push(p.part);
            }
        }
        let part: std::borrow::Cow<'static, str> = match unique.as_slice() {
            [] => std::borrow::Cow::Borrowed(meta.part),
            [one] => std::borrow::Cow::Borrowed(one),
            many => std::borrow::Cow::Owned(many.join(",")),
        };
        let error = outcome.error_message();
        let result = if error.is_some() { "error" } else { "ok" };
        let nanos = meta.started.elapsed().as_nanos();
        let label = if !meta.title.is_empty() {
            meta.title.as_str()
        } else if let Some(cmd) = meta.command.as_deref() {
            cmd
        } else {
            meta.kind.as_str()
        };
        if meta.listed || meta.command.is_some() {
            vidcut_log::info!(
                job = meta.kind.as_str(),
                part = part.as_ref(),
                command = meta.command.as_deref(),
                owner = meta.owner,
                result,
                error,
                nanos,
                "{label}"
            );
        } else {
            vidcut_log::debug!(
                job = meta.kind.as_str(),
                part = part.as_ref(),
                command = meta.command.as_deref(),
                owner = meta.owner,
                result,
                error,
                nanos,
                "{label}"
            );
        }
    }

    pub(in crate::live) fn has_active(&self) -> bool {
        !self.job_controls.is_empty()
    }

    pub(in crate::live) fn has_listed_active(&self) -> bool {
        self.jobs.iter().any(JobInfo::unfinished)
    }

    pub(in crate::live) fn cancel_all_but(&mut self, kept: Option<JobId>) {
        for (id, c) in &self.job_controls {
            if Some(*id) != kept {
                c.cancel();
            }
        }
        self.gates.clear();
        self.layout_gates.clear();
        self.queued_work.clear();
        self.media_turns.clear_waiting();
    }

    pub(in crate::live) fn cancel_unlisted(&mut self, id: JobId) {
        if let Some(c) = self.job_controls.get(&id) {
            c.cancel();
        }
    }

    pub(in crate::live) fn finish_unlisted(&mut self, id: JobId, tx: &Sender<Msg>) {
        self.job_controls.remove(&id);
        self.gates.remove(&id);
        self.layout_gates.remove(&id);
        if let Some(next) = self.layout_turns.ended(id)
            && let Some(go) = self.layout_gates.remove(&next)
        {
            let _ = go.send(());
        }
        if let Some(next) = self.media_turns.ended(id)
            && let Some(q) = self.queued_work.remove(&next)
        {
            spawn::start_work(
                next,
                q.kind,
                q.work,
                q.cancel,
                None,
                None,
                None,
                None,
                tx.clone(),
            );
        }
    }

    pub(in crate::live) fn drain_shutdown(&mut self) -> Vec<Job> {
        let mut out: Vec<Job> = std::mem::take(&mut self.waiting)
            .into_values()
            .filter_map(WaitingJob::into_job)
            .collect();
        out.extend(
            std::mem::take(&mut self.after_tracks)
                .into_iter()
                .map(|(_, _, job)| job),
        );
        out
    }

    fn push_info(&mut self, info: JobInfo) {
        let jobs = Arc::make_mut(&mut self.jobs);
        jobs.push(info);
        let finished = jobs.iter().filter(|j| !j.unfinished()).count();
        if finished > JOBS_KEPT {
            let mut drop = finished - JOBS_KEPT;
            jobs.retain(|j| {
                let gone = drop > 0 && !j.unfinished();
                drop -= usize::from(gone);
                !gone
            });
        }
    }

    fn take_layout_turn(&mut self, id: JobId) -> Receiver<()> {
        let (go, gate) = channel();
        if self.layout_turns.ask(id, false) {
            let _ = go.send(());
            return gate;
        }
        self.layout_gates.insert(id, go);
        gate
    }

    fn take_turn(
        &mut self,
        id: JobId,
        export: bool,
        title: &str,
        progress: Option<&Sender<ReplyEvent>>,
    ) -> Receiver<()> {
        let (go, gate) = channel();
        if self.turns.ask(id, export) {
            let _ = go.send(());
            return gate;
        }
        self.gates.insert(id, go);
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.state = JobState::Queued;
        }
        if let Some(p) = progress {
            let _ = p.send(ReplyEvent::Progress(ProgressReport {
                job: Some(id),
                title: Some(title.to_string()),
                queued: Some(true),
                output: None,
                outputs: None,
                path: None,
                frames: None,
                total: None,
                pass: None,
                passes: None,
                measuring: None,
                stage: None,
                elapsed: None,
            }));
        }
        gate
    }

    pub(in crate::live) fn start_turn(&mut self, id: JobId) {
        if let Some(go) = self.gates.remove(&id) {
            let _ = go.send(());
        }
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.begin();
        }
    }

    pub(in crate::live) fn take_waiting(&mut self, id: JobId) -> Option<WaitingJob> {
        self.waiting.remove(&id)
    }

    pub(in crate::live) fn take_waiting_job(&mut self, id: JobId) -> Option<Job> {
        self.waiting.remove(&id).and_then(WaitingJob::into_job)
    }

    pub(in crate::live) fn take_background_reply(&mut self, id: JobId) -> Option<Job> {
        let is_bg = matches!(
            self.waiting.get(&id),
            Some(WaitingJob::Export {
                background: true,
                ..
            })
        );
        if is_bg {
            return self.waiting.remove(&id).and_then(WaitingJob::into_job);
        }
        None
    }

    pub(in crate::live) fn push_after_tracks(&mut self, id: JobId, then: Envelope, job: Job) {
        self.after_tracks.push((id, then, job));
    }

    pub(in crate::live) fn take_after_tracks(
        &mut self,
        id: Option<JobId>,
    ) -> Option<(JobId, Envelope, Job)> {
        let id = id?;
        let pos = self.after_tracks.iter().position(|a| a.0 == id)?;
        Some(self.after_tracks.remove(pos))
    }

    pub(in crate::live) fn mark_planned(&mut self, id: JobId, plan: JobPlan) -> bool {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.planned(plan);
            return true;
        }
        false
    }

    pub(in crate::live) fn record_progress(
        &mut self,
        id: JobId,
        output: usize,
        progress: vidcut_project::export::notes::Progress,
    ) {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.progressed(output, progress);
        }
    }

    pub(in crate::live) fn record_note(
        &mut self,
        id: JobId,
        note: vidcut_project::export::notes::Note,
    ) -> bool {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.details.note(note);
            return true;
        }
        false
    }

    pub(in crate::live) fn is_listed(&self, id: JobId) -> bool {
        self.jobs.iter().any(|j| j.id == id)
    }

    pub(in crate::live) fn cancel(&mut self, id: JobId) -> Result<JobReport> {
        if !self.is_listed(id) {
            return Err(Error::not_found(format!("no job {id}")));
        }
        if let Some(c) = self.job_controls.get(&id) {
            c.cancel();
        }
        if self.gates.remove(&id).is_some() {
            self.turns.ended(id);
        }
        self.report(id)
    }

    pub(in crate::live) fn pause(&mut self, id: JobId) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(&id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be paused")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Running {
            return Err(Error::invalid(format!("job {id} is not running")));
        }
        exp.render.pause();
        j.pause();
        Ok(crate::live::helpers::job_report(j))
    }

    pub(in crate::live) fn resume(&mut self, id: JobId) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(&id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be resumed")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Paused {
            return Err(Error::invalid(format!("job {id} is not paused")));
        }
        exp.render.resume();
        j.resume();
        Ok(crate::live::helpers::job_report(j))
    }

    pub(in crate::live) fn rewind_target(&self, id: JobId) -> Result<RewindTarget> {
        let Some(ctrl) = self.job_controls.get(&id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be rewound")));
        };
        Ok(RewindTarget {
            project_path: exp.project_path.clone(),
            timeline: exp.timeline,
        })
    }

    pub(in crate::live) fn apply_rewind(
        &mut self,
        id: JobId,
        open_path: &Path,
        snapshot: Project,
        resolved: i64,
    ) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(&id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = ctrl.export.clone() else {
            return Err(Error::invalid(format!("job {id} cannot be rewound")));
        };
        if open_path != exp.project_path.as_path() {
            return Err(Error::invalid(format!(
                "job {id} belongs to another project; open it before rewinding"
            )));
        }
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if !j.rewindable || !matches!(j.state, JobState::Running | JobState::Paused) {
            return Err(Error::invalid(format!(
                "job {id} does not support mid-export rewind"
            )));
        }
        let span_a = j.range.map_or(0, |(a, _)| a);
        let target_j = (resolved - span_a).clamp(0, j.total.saturating_sub(1));
        let _ = exp.rewind_tx.send(snapshot);
        exp.render.request_rewind(target_j);
        j.resume();
        Ok(crate::live::helpers::job_report(j))
    }

    pub(in crate::live) fn end_job_continuing(&mut self, id: JobId) -> (Option<JobId>, bool) {
        self.job_controls.remove(&id);
        self.gates.remove(&id);
        let next_turn = self.turns.ended(id);
        let hearing_ended = self.jobs.iter().any(|j| {
            j.id == id && j.kind.hears() && matches!(j.state, JobState::Queued | JobState::Running)
        });
        if hearing_ended {
            self.hearing = self.hearing.saturating_sub(1);
        }
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            let _ = j.ended_continuing();
        }
        (next_turn, hearing_ended)
    }

    pub(in crate::live) fn end_job(&mut self, id: JobId, result: &Result<Response>) -> EndedJob {
        self.job_controls.remove(&id);
        self.gates.remove(&id);
        let next_turn = self.turns.ended(id);
        let hearing_ended = self.jobs.iter().any(|j| {
            j.id == id && j.kind.hears() && matches!(j.state, JobState::Queued | JobState::Running)
        });
        if hearing_ended {
            self.hearing = self.hearing.saturating_sub(1);
        }
        let summary = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
            .map(|j| {
                let _ = j.ended(result);
                let output = j.params.export_output().map(std::path::Path::to_path_buf);
                EndedSummary {
                    kind: j.kind,
                    origin: j.origin,
                    render: j.render,
                    output,
                    elapsed: j.elapsed,
                }
            });
        EndedJob {
            next_turn,
            hearing_ended,
            summary,
        }
    }

    pub(in crate::live) fn reports(&self) -> Vec<JobReport> {
        self.jobs
            .iter()
            .map(crate::live::helpers::job_report)
            .collect()
    }

    pub(in crate::live) fn report(&self, id: JobId) -> Result<JobReport> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .map(crate::live::helpers::job_report)
            .ok_or_else(|| Error::not_found(format!("no job {id}")))
    }

    pub(in crate::live) fn finished_answer(&self, id: JobId) -> Option<Result<Response>> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .filter(|j| !j.unfinished())
            .map(job_answer)
    }

    pub(in crate::live) fn busy_render(&self, gone: &[RenderJobId]) -> Option<RenderJobId> {
        self.jobs
            .iter()
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .find(|r| gone.contains(r))
    }

    pub(in crate::live) fn busy_renders(&self) -> Vec<RenderJobId> {
        self.jobs
            .iter()
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .collect()
    }

    pub(in crate::live) fn proxies_encoding(
        &self,
        media_ids: &[vidcut_project::model::MediaId],
    ) -> std::collections::HashSet<vidcut_project::model::MediaId> {
        let mut ids = std::collections::HashSet::new();
        for j in self
            .jobs
            .iter()
            .filter(|j| j.kind == JobKind::Proxy && j.unfinished())
        {
            match j.params.proxy_generate_media() {
                Some(Some(list)) => {
                    ids.extend(
                        list.to_vec()
                            .into_iter()
                            .filter(|id| media_ids.contains(id)),
                    );
                }
                _ => ids.extend(media_ids.iter().copied()),
            }
        }
        ids
    }

    pub(in crate::live) fn snapshot_part(&self) -> JobsSnapshot {
        JobsSnapshot {
            jobs: self.jobs.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_export_waits_for_the_first() {
        let mut t = Turns::default();
        let (j1, j2) = (JobId::new(1), JobId::new(2));
        assert_eq!((t.ask(j1, true), t.ask(j2, true)), (true, false));
        assert_eq!(t.ended(j1), Some(j2));
    }

    #[test]
    fn an_export_goes_before_a_waiting_proxy() {
        let mut t = Turns::default();
        let (j1, j2, j3) = (JobId::new(1), JobId::new(2), JobId::new(3));
        t.ask(j1, false);
        t.ask(j2, false);
        t.ask(j3, true);
        assert_eq!(t.ended(j1), Some(j3));
    }

    #[test]
    fn a_job_cancelled_while_waiting_never_gets_a_turn() {
        let mut t = Turns::default();
        let (j1, j2, j3) = (JobId::new(1), JobId::new(2), JobId::new(3));
        t.ask(j1, true);
        t.ask(j2, true);
        t.ask(j3, true);
        t.ended(j2);
        assert_eq!(t.ended(j1), Some(j3));
    }
}
