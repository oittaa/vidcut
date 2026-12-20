use std::path::{Path, PathBuf};

use notify::Watcher as _;

pub struct Watcher {
    inner: notify::RecommendedWatcher,
    armed: Option<(PathBuf, bool)>,
}

impl Watcher {
    pub fn matching(
        relevant: impl Fn(&Path) -> bool + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let inner =
            match notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                match event {
                    Ok(event) => {
                        if !matches!(event.kind, notify::EventKind::Access(_))
                            && event.paths.iter().any(|p| relevant(p))
                        {
                            notify();
                        }
                    }
                    Err(e) => vidcut_log::warn!("file watcher error: {e}"),
                }
            }) {
                Ok(inner) => inner,
                Err(e) => {
                    vidcut_log::warn!("starting file watcher: {e}");
                    return None;
                }
            };
        Some(Self { inner, armed: None })
    }

    pub fn watch_file(path: &Path, notify: impl Fn() + Send + 'static) -> Option<Self> {
        let dir = path.parent()?.to_path_buf();
        let name = path.file_name()?.to_os_string();
        let mut w = Self::matching(move |p| p.file_name() == Some(name.as_os_str()), notify)?;
        w.retarget(&dir, false).then_some(w)
    }

    pub fn watch_toml_dir(dir: &Path, notify: impl Fn() + Send + 'static) -> Option<Self> {
        let mut w = Self::matching(|p| p.extension().is_some_and(|e| e == "toml"), notify)?;
        w.retarget(dir, false).then_some(w)
    }

    pub fn retarget(&mut self, dir: &Path, recursive: bool) -> bool {
        if let Some((prev, prev_rec)) = &self.armed
            && prev == dir
            && *prev_rec == recursive
        {
            return true;
        }
        if let Some((prev, _)) = self.armed.take()
            && let Err(e) = self.inner.unwatch(&prev)
        {
            vidcut_log::warn!("unwatching {}: {e}", prev.display());
        }
        let mode = match recursive {
            true => notify::RecursiveMode::Recursive,
            false => notify::RecursiveMode::NonRecursive,
        };
        match self.inner.watch(dir, mode) {
            Ok(()) => {
                self.armed = Some((dir.to_path_buf(), recursive));
                true
            }
            Err(e) => {
                vidcut_log::warn!("watching {}: {e}", dir.display());
                false
            }
        }
    }
}
