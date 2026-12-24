use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use vidcut_base::Result;
use vidcut_bridge::{JobId, JobKind, JobPlan, Origin, Preview, PreviewAt, Renderer, ReplyEvent};
use vidcut_commands::{Envelope, Request, Response};
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::image::Image;
use vidcut_project::model::{MediaId, TimelineSpace};

use super::draw::ViewerHandle;

pub(crate) type Presented = Box<dyn FnOnce(Option<i64>) + Send>;

pub struct Config {
    pub project: Option<PathBuf>,
    pub create: bool,
    pub viewer: Option<ViewerHandle>,
    pub preview_error: Option<String>,
    pub renderer: Arc<dyn Renderer>,
    pub notify: Arc<dyn Fn() + Send + Sync>,
    pub socket: Option<PathBuf>,
    pub registers_dir: Option<PathBuf>,
    pub bridge_prefs: Option<crate::system::SharedPrefs>,
    pub caches: Option<Arc<crate::caches::EngineCaches>>,
    pub live_plugins: Option<vidcut_render::audio::LivePlugins>,
}

pub(crate) struct Reply {
    pub(super) tx: Sender<ReplyEvent>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) notice: bool,
    pub(super) wake: Option<vidcut_bridge::Wake>,
}

pub(super) struct Answering {
    pub(super) reply: Reply,
    pub(super) result: Result<Response>,
    pub(super) save: Option<u64>,
}

#[derive(Clone, Default)]
pub(in crate::live) struct Pieces(Arc<std::sync::Mutex<Vec<vidcut_log::Piece>>>);

impl Pieces {
    pub(in crate::live) fn record<T>(&self, part: &'static str, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        self.push(part, started.elapsed());
        out
    }

    pub(in crate::live) fn push(&self, part: &'static str, took: std::time::Duration) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(vidcut_log::Piece { part, took });
    }

    pub(in crate::live) fn take(&self) -> Vec<vidcut_log::Piece> {
        std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

#[derive(Default)]
pub(in crate::live) struct LocalPieces(Vec<vidcut_log::Piece>);

impl LocalPieces {
    pub(in crate::live) fn record<T>(&mut self, part: &'static str, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        self.0.push(vidcut_log::Piece {
            part,
            took: started.elapsed(),
        });
        out
    }

    pub(in crate::live) fn into_vec(self) -> Vec<vidcut_log::Piece> {
        self.0
    }
}

pub(crate) struct Job {
    pub(super) started: std::time::Instant,
    pub(super) request: Request,
    pub(super) origin: Origin,
    pub(super) reply: Option<Reply>,
    pub(super) progress: Option<(
        std::sync::mpsc::Sender<vidcut_bridge::ReplyEvent>,
        Arc<std::sync::atomic::AtomicBool>,
    )>,
    pub(super) rev: Option<u64>,
    pub(super) dry_run: bool,
    pub(super) said: Option<String>,
    pub(super) notes: Vec<vidcut_commands::ExportNote>,
    pub(super) pieces: Pieces,
}

impl Job {
    pub(super) fn progress_tx(&self) -> Option<std::sync::mpsc::Sender<vidcut_bridge::ReplyEvent>> {
        self.reply
            .as_ref()
            .map(|r| r.tx.clone())
            .or_else(|| self.progress.as_ref().map(|(tx, _)| tx.clone()))
    }

    pub(super) fn cancel_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .or_else(|| self.progress.as_ref().map(|(_, c)| c.clone()))
            .unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicBool::new(false)))
    }
}

pub(crate) struct InFlight {
    pub(super) job: Option<Job>,
    pub(super) origin: Origin,
    pub(super) envelope: Envelope,
    pub(super) now_ms: u64,
    pub(super) project: Option<(PathBuf, u64)>,
    pub(super) playhead: Option<i64>,
    pub(super) known: vidcut_edit::editor::KnownValues,
    pub(super) fetched_steps: std::collections::HashSet<vidcut_edit::editor::NeedKey>,
    pub(super) handed: Option<crate::env::Handed>,
    pub(super) heard_only: bool,
    pub(super) pieces: Pieces,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct OfflineKey {
    pub(crate) media: MediaId,
    pub(crate) mtime_ns: i64,
    pub(crate) frame: i64,
    pub(crate) size: (u32, u32),
    pub(crate) colors: TimelineSpace,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum WipeKey {
    Still(PathBuf),
    Frame(OfflineKey),
}

pub(crate) enum WipeRequest {
    Still {
        key: WipeKey,
        path: PathBuf,
    },
    Frame {
        key: WipeKey,
        piece: Box<vidcut_plan::render::VideoPiece>,
        fps: vidcut_project::time::Rational,
        size: (u32, u32),
        colors: TimelineSpace,
        filter: vidcut_project::model::ResizeFilter,
    },
}

impl WipeRequest {
    pub(crate) fn key(&self) -> WipeKey {
        match self {
            Self::Still { key, .. } | Self::Frame { key, .. } => key.clone(),
        }
    }
}

#[derive(Clone)]
pub(crate) enum FailedJob {
    Wipe(WipeKey),
    Thumbs { media: MediaId, wanted: String },
    Waveform { media: MediaId, wanted: String },
    Other(JobKind),
}

pub(in crate::live) struct HistoryPreviewWork {
    pub(in crate::live) store: vidcut_storage::Store,
    pub(in crate::live) saving: vidcut_storage::live_file::Saving,
    pub(in crate::live) project: Arc<Project>,
    pub(in crate::live) at: PreviewAt,
    pub(in crate::live) rev: u64,
    pub(in crate::live) past: vidcut_edit::past::Past,
}

pub(crate) enum JobUpdate {
    Planned(JobPlan),
    Progress {
        output: usize,
        progress: vidcut_project::export::notes::Progress,
    },
    Note(vidcut_project::export::notes::Note),
    RenderCache {
        dir: PathBuf,
        step: super::render_work::RenderProgress,
    },
    Voiceover(crate::voiceover::Cue),
}

pub(crate) enum Msg {
    Missing {
        media: HashSet<vidcut_project::model::MediaId>,
        proxies: HashMap<vidcut_project::model::MediaId, PathBuf>,
    },
    Request {
        envelope: Box<Envelope>,
        origin: Origin,
        project: Option<PathBuf>,
        reply: Option<Reply>,
    },
    Picture,
    Presented {
        motion: u64,
        frame: Option<i64>,
    },
    Captured {
        id: u64,
        result: Result<Image>,
    },
    SoundFailed(String),
    DuckWanted(Vec<Unmeasured>),
    WipeWanted(Box<WipeRequest>),
    Saved,
    PreferencesChanged,
    OmarchyChanged,
    JobUpdate {
        id: JobId,
        update: Box<JobUpdate>,
    },
    JobFinished {
        id: JobId,
        outcome: Box<super::owners::jobs::JobOutcome>,
        pieces: Vec<vidcut_log::Piece>,
    },
    Preview(Box<Preview>),
    WindowTask(super::owners::jobs::WindowWork),
    DropSyncSound(Box<dyn vidcut_bridge::SyncSound>),
    Shutdown,
}
