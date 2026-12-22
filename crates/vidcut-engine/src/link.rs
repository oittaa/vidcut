use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, ProgressReport, Response};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub pid: u32,
    pub socket: PathBuf,
    pub project: Option<PathBuf>,
    pub version: String,
}

pub type Handler = dyn Fn(
        Envelope,
        Option<PathBuf>,
        &mut dyn FnMut(Option<ProgressReport>) -> bool,
    ) -> Result<Response>
    + Send
    + Sync;

pub struct Link {
    pub list: fn() -> Vec<Instance>,
    pub alive: fn(u32) -> bool,
    pub socket_path: fn(u32) -> PathBuf,
    pub register: fn(&Instance) -> std::io::Result<()>,
    pub unregister: fn(&Instance),
    pub call: fn(&Path, &Envelope, Option<&Path>, Option<Duration>) -> Result<Response>,
    pub serve: fn(&Path, Arc<Handler>) -> std::io::Result<()>,
}

static LINK: OnceLock<Link> = OnceLock::new();

pub fn install(link: Link) {
    let _ = LINK.set(link);
}

pub(crate) fn list() -> Vec<Instance> {
    LINK.get().map_or_else(Vec::new, |l| (l.list)())
}

pub(crate) fn alive(pid: u32) -> bool {
    LINK.get().is_none_or(|l| (l.alive)(pid))
}

pub(crate) fn socket_path(pid: u32) -> PathBuf {
    LINK.get().map_or_else(
        || PathBuf::from(format!("{pid}.sock")),
        |l| (l.socket_path)(pid),
    )
}

pub(crate) fn register(instance: &Instance) -> std::io::Result<()> {
    match LINK.get() {
        Some(l) => (l.register)(instance),
        None => Ok(()),
    }
}

pub(crate) fn unregister(instance: &Instance) {
    if let Some(l) = LINK.get() {
        (l.unregister)(instance);
    }
}

pub(crate) fn call(
    socket: &Path,
    envelope: &Envelope,
    project: Option<&Path>,
    timeout: Option<Duration>,
) -> Result<Response> {
    match LINK.get() {
        Some(l) => (l.call)(socket, envelope, project, timeout),
        None => Err(Error::no_instance("live control is not installed")),
    }
}

pub(crate) fn serve(socket: &Path, handler: Arc<Handler>) -> std::io::Result<()> {
    match LINK.get() {
        Some(l) => (l.serve)(socket, handler),
        None => Ok(()),
    }
}
