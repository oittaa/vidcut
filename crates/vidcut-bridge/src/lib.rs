mod ask;
mod jobs;
mod pictures;
mod snapshot;
mod stats;
mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use vidcut_base::Result;
use vidcut_commands::{Envelope, Response};

pub use ask::*;
pub use jobs::*;
pub use pictures::*;
pub use snapshot::*;
pub use stats::*;
pub use window::*;

pub trait Engine: Send + Sync {
    fn call(
        &self,
        command: Envelope,
        origin: Origin,
        project: Option<PathBuf>,
        progress: &mut dyn FnMut(Option<ProgressReport>) -> bool,
    ) -> Result<Response>;
    fn send(&self, command: Envelope);
    fn send_drag(&self, command: Envelope);
    fn send_answered(&self, command: Envelope) -> Answer;
    fn ask(&self, command: Envelope, wake: Wake) -> Asked;
    fn read_folder_bg(&self, path: PathBuf, wake: Wake) -> Pending<FolderRuns>;
    fn scan_dropped(&self, paths: Vec<PathBuf>, wake: Wake) -> Pending<DroppedScan>;
    fn otio_file_bg(&self, path: PathBuf, wake: Wake) -> Pending<Result<OtioFile>>;
    fn still_picture_bg(
        &self,
        path: PathBuf,
        height: u32,
        wake: Wake,
    ) -> Pending<Option<vidcut_project::image::Image>>;
    fn title_picture_bg(
        &self,
        fonts: Fonts,
        title: vidcut_project::model::Title,
        size: (u32, u32),
        timeline: u32,
        wake: Wake,
    ) -> Pending<Option<vidcut_project::letters::Sprite>>;
    fn reveal_file(&self, path: PathBuf);
    fn open_file(&self, path: PathBuf);
    fn release_sync_sound(&self, sound: Box<dyn SyncSound>);
    fn quit_after(&self, patience: Duration);
    fn exit_within(&self, patience: Duration);
    fn finish_session(&self);
    fn preview(&self, preview: Preview);
    fn snapshot(&self) -> Arc<Snapshot>;
    fn shutdown(&self);
    fn shutdown_and_wait(&self, patience: Duration);
}

pub type Bridge = Arc<dyn Engine>;

pub struct Started {
    pub engine: Bridge,
    pub viewer: Arc<dyn Viewer>,
}

pub type Start = Box<dyn FnOnce(&Card, Wake, Arc<dyn Renderer>) -> Started>;
