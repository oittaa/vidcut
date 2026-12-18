mod ask;
mod jobs;
mod pictures;
mod snapshot;
mod stats;
mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::Value;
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
        progress: &mut dyn FnMut(Option<Value>) -> bool,
    ) -> Result<Response>;
    fn send(&self, command: Envelope);
    fn send_drag(&self, command: Envelope);
    fn send_answered(&self, command: Envelope) -> Answer;
    fn request(&self, method: &str, params: Value);
    fn request_drag(&self, method: &str, params: Value);
    fn request_answered(&self, method: &str, params: Value) -> Answer;
    fn preview(&self, preview: Preview);
    fn snapshot(&self) -> Arc<Snapshot>;
    fn shutdown(&self);
    fn shutdown_and_wait(&self, patience: Duration);
}

pub type Bridge = Arc<dyn Engine>;

pub struct Started {
    pub engine: Bridge,
    pub viewer: Arc<dyn Viewer>,
    pub session: JoinHandle<()>,
}

pub type Start = Box<dyn FnOnce(&Card, Wake, Arc<dyn Renderer>) -> Started>;
