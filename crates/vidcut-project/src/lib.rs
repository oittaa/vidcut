pub mod analysis;
pub mod auto_color;
pub mod automation;
pub mod camera_raw;
pub mod catalog;
pub mod change;
pub mod clf;
pub mod clip_effects;
pub mod color_spaces;
pub mod composition;
pub mod compressor;
pub mod conform;
pub mod cube;
pub mod cue_text;
pub mod curves;
pub mod dirs;
pub mod disk_cache;
pub mod duck;
pub mod dynamics;
pub mod edited;
pub mod effect_keys;
pub mod equalizer;
pub mod error;
pub mod export;
pub mod fader;
pub mod fades;
pub mod fingerprint;
pub mod folder;
pub mod generators;
pub mod grade;
pub mod grade_keys;
pub mod image;
pub mod insert_memory;
pub mod key_file;
pub mod key_sets;
pub mod keyframes;
pub mod layers;
pub mod lens;
pub mod letters;
pub mod leveler;
pub mod looks;
pub mod lookup;
pub mod loudness;
pub mod lru;
pub mod luts;
pub mod masks;
pub mod model;
pub mod motion;
pub mod nesting;
pub mod noise_reduction;
pub mod otio_json;
pub mod pace;
pub mod patch;
pub mod place;
pub mod playback;
pub mod plugins;
pub mod preferences;
pub mod render_cache;
pub mod renumber;
pub mod retime;
pub mod reverb;
pub mod rich;
pub mod scopes;
pub mod sequence;
pub mod shared;
pub mod shortcuts;
pub mod slate;
pub mod sound_sets;
pub mod sources;
pub mod speakers;
pub mod speech;
pub mod stabilize;
pub mod subtitles;
pub mod tape;
pub mod temp;
pub mod text_modifiers;
pub mod themes;
pub mod threads;
pub mod time;
#[allow(clippy::approx_constant)]
mod tone_tables;
pub mod tracker;
pub mod transcript;
pub mod transitions;
pub mod voices;
pub mod waveform;
pub mod when;
pub mod window_key;

pub use error::{Error, ErrorCode, Result};
pub use model::Project;

pub fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VIDCUT_DEBUG").is_some())
}

#[macro_export]
macro_rules! debug {
    ($area:literal, $($arg:tt)*) => {
        if $crate::debug() {
            eprintln!("[{}] {}", $area, format_args!($($arg)*));
        }
    };
}
