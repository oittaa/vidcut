use std::path::Path;
use std::sync::mpsc::Sender;

use vidcut_storage::settings::watch::Watcher;

use crate::live::Msg;

pub(in crate::live) fn watcher(
    relevant: impl Fn(&Path) -> bool + Send + 'static,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<Watcher> {
    Watcher::matching(relevant, move || {
        let _ = inbox.send(changed());
    })
}

pub(in crate::live) fn watch_dir(
    dir: &Path,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<Watcher> {
    Watcher::watch_toml_dir(dir, move || {
        let _ = inbox.send(changed());
    })
}

pub(in crate::live) fn watch(
    path: &Path,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<Watcher> {
    Watcher::watch_file(path, move || {
        let _ = inbox.send(changed());
    })
}
