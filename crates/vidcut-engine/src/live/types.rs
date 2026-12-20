use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use vidcut_base::Result;
use vidcut_bridge::{JobId, JobPlan, Origin, Preview, PreviewAt, Renderer, ReplyEvent};
use vidcut_commands::{Envelope, Request, Response};
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::image::Image;
use vidcut_project::model::TimelineSpace;

use super::draw::ViewerHandle;
use super::owners::playback::render_cache;
use crate::env::Handed;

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
}

pub(crate) struct Reply {
    pub(super) tx: Sender<ReplyEvent>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) notice: bool,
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
    pub(super) encode_id: Option<JobId>,
    pub(super) handed: Option<crate::env::Handed>,
    pub(super) heard_only: bool,
    pub(super) pieces: Pieces,
}

pub(crate) enum Msg {
    Missing {
        media: HashSet<vidcut_project::model::MediaId>,
        proxies: HashMap<vidcut_project::model::MediaId, PathBuf>,
    },
    Request {
        envelope: Envelope,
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
    TaskDone {
        job: Job,
        result: Box<Result<Response>>,
    },
    Made {
        job: Job,
        result: Result<(PathBuf, Vec<String>)>,
    },
    Measured {
        job: Box<Job>,
        envelope: Envelope,
        result: Result<Handed>,
        encode: Option<JobId>,
        project: Option<(PathBuf, u64)>,
        playhead: Option<i64>,
    },
    NeedDone {
        inflight: Box<InFlight>,
        result: Result<crate::env::NeedValue>,
    },
    MasksMade {
        failed: Vec<String>,
        error: Option<String>,
    },
    Colors(Arc<Project>, TimelineSpace),
    SoundFailed(String),
    DuckWanted(Vec<Unmeasured>),
    DuckHeard {
        measured: Vec<Unmeasured>,
        kept: Vec<(
            crate::env::MeasureKey,
            vidcut_plan::render::ducking::Measured,
        )>,
        failed: Option<String>,
        failed_ids: Vec<Unmeasured>,
    },
    Saved,
    PreferencesChanged,
    LayoutUpdated {
        locked: Option<bool>,
        active: Option<String>,
    },
    OmarchyChanged,
    Previewed {
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
    },
    Thumbs {
        media: vidcut_project::model::MediaId,
        wanted: String,
        result: std::result::Result<bool, String>,
    },
    Waveform {
        media: vidcut_project::model::MediaId,
        wanted: String,
        result: std::result::Result<vidcut_project::waveform::Waveform, String>,
    },
    JobPlanned {
        id: JobId,
        plan: JobPlan,
    },
    JobProgress {
        id: JobId,
        output: usize,
        progress: vidcut_project::export::notes::Progress,
    },
    JobNote {
        id: JobId,
        note: vidcut_project::export::notes::Note,
    },
    JobFinished {
        id: JobId,
        outcome: Box<super::owners::jobs::JobOutcome>,
        pieces: Vec<vidcut_log::Piece>,
    },
    Preview(Preview),
    RenderCache(render_cache::Event),
    Shutdown,
}
