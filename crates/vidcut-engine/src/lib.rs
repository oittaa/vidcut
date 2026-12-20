#![recursion_limit = "256"]

pub mod answers;
pub(crate) mod cache_store;
pub(crate) mod caches;
pub mod env;
pub(crate) mod export;
pub mod ipc;
pub mod live;
pub(crate) mod look;
pub(crate) mod looks;
pub mod project_file;
pub(crate) mod queue;
pub(crate) mod registers;
pub(crate) mod render_caches;
pub(crate) mod reset;
pub(crate) mod services;
pub mod session;
pub(crate) mod storyboard;
pub mod system;
pub mod tapes;
pub(crate) mod thumbcache;

pub mod plugin_process {
    pub use vidcut_plugins::{HOST_FLAG, SCAN_FLAG, run_host_worker, run_scan_command};
}

pub fn ready() {
    crate::cache_store::ready();
}

pub(crate) fn load_lut(
    path: &std::path::Path,
) -> vidcut_media::error::Result<vidcut_draw::screen::Lut> {
    let file = vidcut_media::files::read_lut(path)?;
    vidcut_draw::screen::load_lut(path, file.stamp, &file.bytes)
}

pub(crate) fn present_fonts(
    p: &vidcut_project::Project,
) -> Vec<vidcut_project::model::ProjectFont> {
    p.fonts().into_iter().filter(|f| f.path.is_file()).collect()
}

pub(crate) fn font_set(files: &[vidcut_project::model::ProjectFont]) -> vidcut_draw::burn::FontSet {
    if let Some(set) = vidcut_draw::burn::FontSet::cached(files) {
        return set;
    }
    let bytes = vidcut_media::files::read_fonts(files, vidcut_draw::burn::PROJECT_FONTS_MAX_BYTES);
    vidcut_draw::burn::FontSet::from_bytes(files, bytes)
}

pub(crate) fn piece_stamp(piece: &vidcut_plan::render::VideoPiece) -> (u64, i64) {
    match piece {
        vidcut_plan::render::VideoPiece::Source { path, .. } => {
            vidcut_media::files::stamp(path).unwrap_or((0, 0))
        }
        _ => (0, 0),
    }
}
