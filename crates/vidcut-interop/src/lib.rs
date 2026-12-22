pub mod bundle;
pub mod otio;
pub mod otio_json;
pub mod still;
pub mod subtitles;

pub use bundle::{TimelineFile, Unpacked, read_timeline_file};

pub fn write_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", parent.display())))?;
    }
    vidcut_system::temp::write(path, bytes)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

#[cfg(test)]
extern crate self as vidcut_interop;
#[cfg(test)]
#[path = "otio/tests.rs"]
mod otio_tests;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../vidcut-edit/src/tests/support.rs"]
mod test_support;
#[cfg(test)]
mod tests;
