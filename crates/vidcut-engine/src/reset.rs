use vidcut_base::{Error, Result};
use vidcut_commands::ResetAnswer;

pub(crate) fn run(
    saved: bool,
    keep_downloads: bool,
    dry_run: bool,
    playback_files: Option<&vidcut_settings::preferences::PlaybackFiles>,
) -> Result<ResetAnswer> {
    let running = crate::ipc::registry::list();
    if let Some(other) = running.iter().find(|i| i.pid != std::process::id()) {
        return Err(Error::conflict(format!(
            "a vidcut GUI is running (pid {}), and it would write its settings back: close it \
             first, or use Reset vidcut… in its Preferences",
            other.pid
        )));
    }
    let mut keep = Vec::new();
    if let Some(f) = playback_files {
        keep.extend(
            [&f.folder, &f.render_cache]
                .into_iter()
                .filter(|d| d.is_absolute())
                .cloned(),
        );
    }
    vidcut_storage::reset::run(saved, keep_downloads, dry_run, &keep, vidcut_log::new_file)
}
