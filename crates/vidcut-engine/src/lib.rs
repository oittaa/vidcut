#![recursion_limit = "256"]

mod ai_models;
pub mod answers;
pub(crate) mod cache_store;
pub(crate) mod caches;
pub mod env;
pub(crate) mod export;
pub(crate) mod file_manager;
pub mod link;
pub mod live;
pub(crate) mod look;
pub(crate) mod looks;
pub mod project_file;
pub(crate) mod queue;
pub(crate) mod registers;
pub mod render_caches;
pub(crate) mod reset;
pub(crate) mod services;
pub mod session;
pub(crate) mod storyboard;
pub mod system;
pub mod tapes;
pub(crate) mod thumbcache;
pub(crate) mod voiceover;

pub mod plugin_process {
    pub use vidcut_plugins::{HOST_FLAG, SCAN_FLAG, run_host_worker, run_scan_command};
}

pub fn ready() {
    crate::cache_store::ready();
}

pub(crate) fn present_fonts(
    p: &vidcut_project::Project,
) -> Vec<vidcut_project::model::ProjectFont> {
    p.fonts().into_iter().filter(|f| f.path.is_file()).collect()
}
