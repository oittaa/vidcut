pub mod describe;
pub mod editor;
pub mod multicam;
pub mod ops;
pub mod past;
pub mod registers;
pub mod settings;
pub mod transcripts;
pub mod validate;
pub mod values;

pub use editor::{Editor, History, ProbedMedia};
pub use settings::EditSettings;

#[cfg(test)]
extern crate self as vidcut_edit;
#[cfg(test)]
#[allow(dead_code)]
#[path = "tests/support.rs"]
mod test_support;
#[cfg(test)]
mod tests;
