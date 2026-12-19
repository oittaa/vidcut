use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use notify::Watcher;
use vidcut_base::Result;
use vidcut_commands::steps::Steps;
use vidcut_commands::{Envelope, ProjectCommand, Request, Response};
use vidcut_edit::Editor;
use vidcut_project::Project;
use vidcut_project::model::Settings;
use vidcut_storage::Store;
use vidcut_storage::live_file::{LiveFile, Saved, Saving, Written};

use super::Msg;

pub(crate) struct OpenProject {
    pub store: Arc<Store>,
    pub editor: Editor,
    file: LiveFile,
    opened: u64,
    _watcher: Option<notify::RecommendedWatcher>,
}

pub(crate) struct New {
    pub settings: Settings,
    pub replace: bool,
}

impl OpenProject {
    pub(crate) fn open(path: &Path, create: Option<New>, inbox: Sender<Msg>) -> Result<Self> {
        if let Some(new) = create {
            let project = Project::new(new.settings);
            if new.replace {
                Store::replace(path, &project)?;
            } else {
                Store::create(path, &project)?;
            }
        }
        let opened = vidcut_system::time::now_ms();
        let saved = inbox.clone();
        let (file, loaded) =
            LiveFile::open(path, vidcut_edit::validate::check_loaded, move || {
                let _ = saved.send(Msg::Saved);
            })?;
        let editor = crate::project_file::editor_from_loaded(loaded, Some(opened));
        let store = file.store().clone();
        let watcher = watch_project(store.path(), inbox, || Msg::FileChanged);
        Ok(Self {
            store,
            editor,
            file,
            opened,
            _watcher: watcher,
        })
    }

    fn apply_written(&mut self, written: Vec<Written>) {
        apply_written(&mut self.editor, written);
    }

    pub(crate) fn project(&self) -> &Project {
        self.editor.project()
    }

    pub(crate) fn steps(&mut self) -> Result<Arc<Steps>> {
        match self.editor.known_steps() {
            Some(steps) => Ok(steps),
            None => {
                let editor = &mut self.editor;
                self.file.read(|written| {
                    apply_written(editor, written);
                    editor.history_steps()
                })
            }
        }
    }

    pub(crate) fn refresh(&mut self) -> Result<bool> {
        let (written, newer) = self.file.refresh()?;
        self.apply_written(written);
        Ok(match newer {
            Some(loaded) => {
                self.editor = crate::project_file::editor_from_loaded(loaded, Some(self.opened));
                true
            }
            None => false,
        })
    }

    pub(crate) fn apply(
        &mut self,
        envelope: Envelope,
        settings: &vidcut_edit::EditSettings,
        env: &crate::env::AvEnv,
        playhead: Option<i64>,
    ) -> (Result<Response>, bool) {
        let mutation = envelope.request.is_mutation();
        let history = matches!(
            envelope.request,
            Request::Project(ProjectCommand::HistoryGet { .. })
        );
        let apply =
            |editor: &mut Editor| crate::env::apply_sync(editor, envelope, settings, env, playhead);
        if !mutation {
            let refreshed = self.refresh().unwrap_or(false);
            let result = match history {
                true => {
                    let editor = &mut self.editor;
                    self.file.read(|written| {
                        apply_written(editor, written);
                        apply(editor)
                    })
                }
                false => apply(&mut self.editor),
            };
            return (result, refreshed);
        }
        let (editor, opened) = (&mut self.editor, self.opened);
        match self.file.edit(|written, newer| {
            apply_written(editor, written);
            if let Some(loaded) = newer {
                *editor = crate::project_file::editor_from_loaded(loaded, Some(opened));
            }
            let was = editor.unsaved();
            let result = apply(editor);
            let slices = match editor.unsaved() != was {
                true => editor.take_writes(),
                false => Vec::new(),
            };
            (result, slices)
        }) {
            Ok(edited) => (edited.result, edited.changed || edited.refreshed),
            Err(e) => (Err(e), false),
        }
    }

    pub(crate) fn commit_with(
        &mut self,
        output: vidcut_edit::editor::EditOutput,
        mutation: bool,
        after_pg: impl FnOnce(Option<&vidcut_project::model::PowerGradesDelta>) -> Result<()>,
    ) -> (Result<Response>, bool) {
        if !mutation || !output.commits() {
            return (Ok(output.response), false);
        }
        let (editor, opened) = (&mut self.editor, self.opened);
        match self.file.edit(|written, newer| {
            apply_written(editor, written);
            if let Some(loaded) = newer {
                *editor = crate::project_file::editor_from_loaded(loaded, Some(opened));
            }
            let was = editor.unsaved();
            let result = editor.commit_with(output, after_pg);
            let slices = match editor.unsaved() != was {
                true => editor.take_writes(),
                false => Vec::new(),
            };
            (result, slices)
        }) {
            Ok(edited) => (edited.result, edited.changed || edited.refreshed),
            Err(e) => (Err(e), false),
        }
    }

    pub(crate) fn read<T>(&mut self, f: impl FnOnce(&mut Editor) -> T) -> T {
        let editor = &mut self.editor;
        self.file.read(|written| {
            apply_written(editor, written);
            f(editor)
        })
    }

    pub(crate) fn untold_save(&self) -> Option<u64> {
        self.file.untold()
    }

    pub(crate) fn store_between_saves(&self) -> &Store {
        self.file.store_between_saves()
    }

    pub(crate) fn save_failed(&self) -> bool {
        self.file.failed()
    }

    pub(crate) fn until_saved(&self) -> Saving {
        self.file.until_saved()
    }

    pub(crate) fn saved(&mut self) -> Vec<Saved> {
        let (written, saved) = self.file.saved();
        self.apply_written(written);
        saved
    }

    pub(crate) fn compact(&self) {
        let store = Arc::clone(&self.store);
        let _ = vidcut_system::threads::spawn(
            "vidcut-history",
            vidcut_system::threads::Work::Job,
            move || store.compact(),
        );
    }

    pub(crate) fn close(&mut self) -> Vec<Saved> {
        let (written, saved) = self.file.close();
        self.apply_written(written);
        self.editor.close_db();
        saved
    }
}

fn apply_written(editor: &mut Editor, written: Vec<Written>) {
    for w in written {
        editor.saved(w.moves, &w.meta, w.added);
    }
}

pub(super) fn unsaved_warning(e: &vidcut_base::Error) -> String {
    format!(
        "the edit isn't saved ({}); the next edit tries again",
        e.message
    )
}

pub(super) fn watcher(
    relevant: impl Fn(&Path) -> bool + Send + 'static,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<notify::RecommendedWatcher> {
    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && !matches!(event.kind, notify::EventKind::Access(_))
            && event.paths.iter().any(|p| relevant(p))
        {
            let _ = inbox.send(changed());
        }
    })
    .ok()
}

pub(super) fn watch_dir(
    dir: &Path,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<notify::RecommendedWatcher> {
    let mut watcher = watcher(
        |p| p.extension().is_some_and(|e| e == "toml"),
        inbox,
        changed,
    )?;
    watcher
        .watch(dir, notify::RecursiveMode::NonRecursive)
        .ok()?;
    Some(watcher)
}

pub(super) fn watch(
    path: &Path,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<notify::RecommendedWatcher> {
    let dir = path.parent()?.to_path_buf();
    let name = path.file_name()?.to_os_string();
    let mut watcher = watcher(
        move |p| p.file_name() == Some(name.as_os_str()),
        inbox,
        changed,
    )?;
    watcher
        .watch(&dir, notify::RecursiveMode::NonRecursive)
        .ok()?;
    Some(watcher)
}

fn watch_project(
    path: &Path,
    inbox: Sender<Msg>,
    changed: fn() -> Msg,
) -> Option<notify::RecommendedWatcher> {
    let dir = path.parent()?.to_path_buf();
    let name = path.file_name()?.to_os_string();
    let mut wal = name.clone();
    wal.push("-wal");
    let mut journal = name.clone();
    journal.push("-journal");
    let mut watcher = watcher(
        move |p| {
            p.file_name().is_some_and(|f| {
                f == name.as_os_str() || f == wal.as_os_str() || f == journal.as_os_str()
            })
        },
        inbox,
        changed,
    )?;
    watcher
        .watch(&dir, notify::RecursiveMode::NonRecursive)
        .ok()?;
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use vidcut_base::Error;

    use super::*;

    #[test]
    fn a_failed_write_says_the_edit_is_made_but_not_saved() {
        assert_eq!(
            unsaved_warning(&Error::internal("disk full")),
            "the edit isn't saved (disk full); the next edit tries again"
        );
    }

    fn opened(dir: &Path) -> OpenProject {
        let (inbox, _) = std::sync::mpsc::channel();
        let new = New {
            settings: Settings::default(),
            replace: false,
        };
        OpenProject::open(&dir.join("p.vidcut"), Some(new), inbox).unwrap()
    }

    #[test]
    fn reload_after_own_save_returns_false() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        let settings = env.settings_for(&add.request);
        let (res, _) = open.apply(add, &settings, &env, None);
        res.unwrap();
        open.until_saved().wait();
        assert!(!open.refresh().unwrap());
    }

    #[test]
    fn reload_rejects_external_writer_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let ext = Store::open(open.store.path()).unwrap();
        let add_b =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "b"}}))
                .unwrap();
        let settings = env.settings_for(&add_b.request);
        let err = crate::project_file::transact(&ext, |ed| {
            crate::env::apply_sync(ed, add_b, &settings, &env, None)
        })
        .err()
        .unwrap();
        assert_eq!(err.code, vidcut_base::error::ErrorCode::Conflict);
        assert!(open.project().bins.is_empty());
    }

    #[test]
    fn close_releases_history_handle_so_replace_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        let settings = env.settings_for(&add.request);
        open.apply(add, &settings, &env, None).0.unwrap();
        let _ = open.steps().unwrap();
        let path = open.store.path().to_path_buf();
        open.close();
        let (inbox, _) = std::sync::mpsc::channel();
        let replaced = OpenProject::open(
            &path,
            Some(New {
                settings: Settings::default(),
                replace: true,
            }),
            inbox,
        )
        .unwrap();
        assert!(replaced.project().bins.is_empty());
    }
}
