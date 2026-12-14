use std::sync::mpsc::{self, Receiver};

use vidcut_project::playback::OutputDevice;

use super::Wake;
use crate::threads::{self, Work};

pub fn debug() -> bool {
    vidcut_av::debug()
}

pub fn ffmpeg_version() -> String {
    vidcut_av::ffmpeg_version()
}

pub fn ffmpeg_release() -> String {
    vidcut_av::ffmpeg_release()
}

pub fn pixel_depth(format: &str) -> u8 {
    vidcut_av::probe::pixel_depth(format)
}

pub fn pixel_chroma(format: &str) -> Option<String> {
    vidcut_av::probe::pixel_chroma(format)
}

pub fn decoder_label(name: &str) -> Option<&'static str> {
    vidcut_av::hw::Kind::named(name).map(|k| k.label())
}

pub fn audio_outputs(wake: Wake) -> Receiver<Result<Vec<OutputDevice>, String>> {
    let (tx, rx) = mpsc::channel();
    let _ = threads::spawn("vidcut-audio-devices", Work::Interactive, move || {
        let _ = tx.send(vidcut_av::player::output_devices().map_err(|e| e.to_string()));
        wake();
    });
    rx
}
