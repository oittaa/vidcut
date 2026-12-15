use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use serde_json::Value;
use vidcut_bridge::{JobPlan, Origin, Preview, PreviewAt, Renderer, ReplyEvent};
use vidcut_commands::steps::Call;
use vidcut_commands::{Envelope, Response};
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::image::Image;
use vidcut_project::model::TimelineSpace;
use vidcut_project::shared::Shared;
use vidcut_project::{Project, Result};

use super::draw::ViewerHandle;
use super::render_cache;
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

pub(crate) struct Job {
    pub(super) method: String,
    pub(super) params: Shared<Value>,
    pub(super) origin: Origin,
    pub(super) reply: Option<Reply>,
    pub(super) rev: Option<u64>,
    pub(super) dry_run: bool,
    pub(super) said: Option<String>,
    pub(super) notes: Vec<Value>,
}

impl Job {
    pub(super) fn call(&self) -> Shared<Call> {
        Shared::new(Call {
            method: self.method.clone(),
            params: self.params.clone(),
        })
    }
}

pub(crate) enum Msg {
    Missing {
        media: HashSet<String>,
        proxies: HashMap<String, PathBuf>,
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
        result: Result<Response>,
    },
    Made {
        job: Job,
        result: Result<(PathBuf, Vec<String>)>,
    },
    Measured {
        job: Job,
        envelope: Envelope,
        result: Result<Handed>,
        encode: Option<String>,
        project: Option<PathBuf>,
        playhead: Option<i64>,
    },
    MasksMade {
        failed: Vec<String>,
        error: Option<String>,
    },
    Colors {
        serial: u64,
        colors: TimelineSpace,
    },
    SoundPlanned {
        serial: u64,
        sound: Arc<vidcut_plan::render::Sound>,
        missing: Vec<Unmeasured>,
        error: Option<String>,
    },
    DuckHeard {
        measured: Vec<Unmeasured>,
        kept: Vec<(
            crate::env::MeasureKey,
            vidcut_plan::render::ducking::Measured,
        )>,
        failed: Option<String>,
        failed_ids: Vec<Unmeasured>,
    },
    FileChanged,
    SaveEvents,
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
        media: String,
        wanted: String,
        result: std::result::Result<bool, String>,
    },
    Waveform {
        media: String,
        wanted: String,
        result: std::result::Result<vidcut_project::waveform::Waveform, String>,
    },
    JobPlanned {
        id: String,
        plan: JobPlan,
    },
    JobProgress {
        id: String,
        output: usize,
        progress: vidcut_project::export::notes::Progress,
    },
    JobNote {
        id: String,
        note: vidcut_project::export::notes::Note,
    },
    JobDone {
        id: String,
        result: Result<Response>,
        rendered_clips: Vec<String>,
    },
    Preview(Preview),
    RenderCache(render_cache::Event),
    Shutdown,
}
