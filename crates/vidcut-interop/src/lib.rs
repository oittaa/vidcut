pub mod bundle;
pub mod otio;
pub mod otio_json;
pub mod still;
pub mod subtitles;

pub use bundle::{TimelineFile, Unpacked, read_timeline_file};
pub use vidcut_system::temp::write_file;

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
