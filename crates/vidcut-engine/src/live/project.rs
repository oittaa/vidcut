use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use notify::Watcher;
use vidcut_commands::steps::Steps;
use vidcut_commands::{Envelope, Response};
use vidcut_core::store::{FileId, Saved};
use vidcut_core::{BatchOutcome, Editor, Env, PendingSave, SaveAck, StepsCache, Store};
use vidcut_project::model::Settings;
use vidcut_project::threads::{Work, spawn};
use vidcut_project::{Error, Project, Result};

use super::Msg;

const SETTLE_IDLE: Duration = Duration::from_secs(1);

struct SaveJob {
    epoch: u64,
    full_retry: bool,
    pending: PendingSave,
}

enum SaveMsg {
    Commit(SaveJob),
    RetryIfUnchanged {
        epoch: u64,
        pending: PendingSave,
        reply: Sender<bool>,
    },
    Flush(Sender<()>),
    CheckExternal {
        epoch: u64,
    },
    ExternalSync {
        epoch: u64,
        reply: Sender<Result<Option<Editor>>>,
    },
    Close(Sender<()>),
}

enum SaveEvent {
    Committed {
        epoch: u64,
        jobs: usize,
        ack: Box<SaveAck>,
    },
    Skipped {
        epoch: u64,
        jobs: usize,
    },
    Failed {
        epoch: u64,
        jobs: usize,
        error: Error,
    },
    ExternalConflict {
        epoch: u64,
        jobs: usize,
    },
    ExternalLoaded {
        epoch: u64,
        editor: Box<Editor>,
    },
    ExternalError {
        error: Error,
    },
}

pub(super) struct SaveDrain {
    pub warning: Option<String>,
    pub external_reloaded: bool,
}

struct SaveWorker {
    store: Arc<Store>,
    file_id: Option<FileId>,
    data_version: Option<i64>,
    saved_state: Option<Project>,
    base_generation: u64,
    opened: u64,
    needs_settle: bool,
    halted: bool,
    min_epoch: u64,
    inbox: Sender<Msg>,
    events: Sender<SaveEvent>,
}

impl SaveWorker {
    fn emit(&self, ev: SaveEvent) {
        let _ = self.events.send(ev);
        let _ = self.inbox.send(Msg::SaveEvents);
    }

    fn run(mut self, rx: Receiver<SaveMsg>) {
        let mut deferred: Option<SaveMsg> = None;
        loop {
            let msg = if let Some(m) = deferred.take() {
                m
            } else if self.needs_settle {
                match rx.recv_timeout(SETTLE_IDLE) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => {
                        self.store.settle_live();
                        self.needs_settle = false;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                }
            };
            match msg {
                SaveMsg::Commit(job) => {
                    let epoch = job.epoch;
                    if epoch < self.min_epoch {
                        self.halted = true;
                        self.emit(SaveEvent::ExternalConflict { epoch, jobs: 1 });
                        continue;
                    }
                    if self.halted && !job.full_retry {
                        self.emit(SaveEvent::Skipped { epoch, jobs: 1 });
                        continue;
                    }
                    if job.full_retry {
                        self.halted = false;
                    }
                    let mut jobs = 1usize;
                    let mut moved = job.pending.moved;
                    let mut moved_count = job.pending.moved_count;
                    let mut project = job.pending.project;
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            SaveMsg::Commit(more) if more.epoch == epoch && !more.full_retry => {
                                jobs += 1;
                                moved.extend(more.pending.moved);
                                moved_count += more.pending.moved_count;
                                project = more.pending.project;
                            }
                            other => {
                                deferred = Some(other);
                                break;
                            }
                        }
                    }
                    self.commit_batch(epoch, jobs, project, &moved, moved_count);
                }
                SaveMsg::RetryIfUnchanged {
                    epoch,
                    pending,
                    reply,
                } => {
                    if epoch < self.min_epoch {
                        self.halted = true;
                        let _ = reply.send(false);
                        continue;
                    }
                    let saved = match self.store.save_batch(
                        &mut self.file_id,
                        &mut self.data_version,
                        self.saved_state.as_ref(),
                        self.base_generation,
                        &pending.project,
                        &pending.moved,
                        pending.moved_count,
                    ) {
                        Ok(BatchOutcome::Saved(ack)) => {
                            self.saved_state = Some(pending.project);
                            self.base_generation = ack.db_generation();
                            self.store.settle_live();
                            self.needs_settle = false;
                            self.halted = false;
                            self.emit(SaveEvent::Committed {
                                epoch,
                                jobs: 0,
                                ack,
                            });
                            true
                        }
                        Ok(BatchOutcome::ExternalChanged) | Err(_) => {
                            self.halted = true;
                            false
                        }
                    };
                    let _ = reply.send(saved);
                }
                SaveMsg::Flush(reply) => {
                    if self.needs_settle {
                        self.store.settle_live();
                        self.needs_settle = false;
                    }
                    let _ = reply.send(());
                }
                SaveMsg::CheckExternal { epoch } => {
                    match self
                        .store
                        .reload_if_changed(&mut self.file_id, &mut self.data_version)
                    {
                        Ok(Some(mut editor)) => {
                            editor.opened_at(self.opened);
                            self.saved_state = editor.saved_state().cloned();
                            self.base_generation = editor.db_generation();
                            self.halted = false;
                            self.min_epoch = self.min_epoch.max(epoch + 1);
                            self.emit(SaveEvent::ExternalLoaded {
                                epoch,
                                editor: Box::new(editor),
                            });
                        }
                        Ok(None) => {}
                        Err(error) => self.emit(SaveEvent::ExternalError { error }),
                    }
                }
                SaveMsg::ExternalSync { epoch, reply } => {
                    if self.needs_settle {
                        self.store.settle_live();
                        self.needs_settle = false;
                    }
                    let res = match self
                        .store
                        .reload_if_changed(&mut self.file_id, &mut self.data_version)
                    {
                        Ok(Some(mut editor)) => {
                            editor.opened_at(self.opened);
                            self.saved_state = editor.saved_state().cloned();
                            self.base_generation = editor.db_generation();
                            self.halted = false;
                            self.min_epoch = self.min_epoch.max(epoch + 1);
                            Ok(Some(editor))
                        }
                        Ok(None) => Ok(None),
                        Err(e) => Err(e),
                    };
                    let _ = reply.send(res);
                }
                SaveMsg::Close(reply) => {
                    self.store.close();
                    self.needs_settle = false;
                    let _ = reply.send(());
                    break;
                }
            }
        }
    }

    fn commit_batch(
        &mut self,
        epoch: u64,
        jobs: usize,
        project: Project,
        moved: &[vidcut_core::editor::Moved],
        moved_count: usize,
    ) {
        match self.store.save_batch(
            &mut self.file_id,
            &mut self.data_version,
            self.saved_state.as_ref(),
            self.base_generation,
            &project,
            moved,
            moved_count,
        ) {
            Ok(BatchOutcome::Saved(ack)) => {
                self.saved_state = Some(project);
                self.base_generation = ack.db_generation();
                self.needs_settle = true;
                let compact = ack.compact();
                self.emit(SaveEvent::Committed { epoch, jobs, ack });
                if compact {
                    let _ = self.store.compact();
                    if let Ok(g) = self.store.history_generation() {
                        self.base_generation = g;
                    }
                }
            }
            Ok(BatchOutcome::ExternalChanged) => {
                self.halted = true;
                self.emit(SaveEvent::ExternalConflict { epoch, jobs });
            }
            Err(error) => {
                self.halted = true;
                self.emit(SaveEvent::Failed { epoch, jobs, error });
            }
        }
    }
}

pub(crate) struct OpenProject {
    pub store: Arc<Store>,
    pub editor: Editor,
    pub unsaved: Option<String>,
    pub(crate) save_failed: bool,
    steps: StepsCache,
    _watcher: Option<notify::RecommendedWatcher>,
    writer_tx: Option<Sender<SaveMsg>>,
    writer_handle: Option<JoinHandle<()>>,
    ack_rx: Receiver<SaveEvent>,
    epoch: u64,
    in_flight: usize,
}

impl Drop for OpenProject {
    fn drop(&mut self) {
        self.close();
    }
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
        let store = Arc::new(Store::open(path)?);
        let opened = vidcut_project::when::now_ms();
        let mut file_id = None;
        let mut data_version = None;
        let mut editor = store.load_live(&mut file_id, &mut data_version)?;
        editor.opened_at(opened);
        let watcher = watch_project(store.path(), inbox.clone(), || Msg::FileChanged);
        let (writer_tx, writer_rx) = channel();
        let (ack_tx, ack_rx) = channel();
        let worker = SaveWorker {
            store: Arc::clone(&store),
            file_id,
            data_version,
            saved_state: editor.saved_state().cloned(),
            base_generation: editor.db_generation(),
            opened,
            needs_settle: false,
            halted: false,
            min_epoch: 0,
            inbox,
            events: ack_tx,
        };
        let writer_handle = spawn("vidcut-save", Work::Job, move || worker.run(writer_rx))
            .map_err(|e| Error::internal(format!("failed to start save worker: {e}")))?;
        Ok(Self {
            store,
            editor,
            unsaved: None,
            save_failed: false,
            steps: StepsCache::default(),
            _watcher: watcher,
            writer_tx: Some(writer_tx),
            writer_handle: Some(writer_handle),
            ack_rx,
            epoch: 0,
            in_flight: 0,
        })
    }

    pub(crate) fn drain_save_events(&mut self) -> SaveDrain {
        let mut warning = None;
        let mut external_reloaded = false;
        while let Ok(ev) = self.ack_rx.try_recv() {
            match ev {
                SaveEvent::Committed { epoch, jobs, ack } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = false;
                    self.unsaved = None;
                    self.editor.ack_saved(*ack);
                    self.editor.advance_steps_cache(&mut self.steps);
                }
                SaveEvent::Skipped { epoch, jobs } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                }
                SaveEvent::Failed { epoch, jobs, error } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = true;
                    self.editor.fail_save();
                    let msg = unsaved_warning(&Err(error));
                    self.unsaved = msg.clone();
                    warning = msg;
                }
                SaveEvent::ExternalConflict { epoch, jobs } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = true;
                    self.editor.fail_save();
                    let msg = unsaved_warning(&Err(Error::conflict(
                        "the project file changed outside vidcut",
                    )));
                    self.unsaved = msg.clone();
                    warning = msg;
                }
                SaveEvent::ExternalLoaded { epoch, editor } if epoch == self.epoch => {
                    if self.in_flight == 0 && !self.save_failed {
                        self.editor = *editor;
                        self.epoch += 1;
                        self.steps = StepsCache::default();
                        self.save_failed = false;
                        self.unsaved = None;
                        external_reloaded = true;
                    }
                }
                SaveEvent::ExternalError { error } => {
                    warning = Some(format!("reloading the project: {}", error.message));
                }
                _ => {}
            }
        }
        SaveDrain {
            warning,
            external_reloaded,
        }
    }

    pub(crate) fn check_external(&mut self) {
        let _ = self.drain_save_events();
        if let Some(tx) = &self.writer_tx {
            let _ = tx.send(SaveMsg::CheckExternal { epoch: self.epoch });
        }
    }

    pub(crate) fn project(&self) -> &Project {
        self.editor.project()
    }

    pub(crate) fn steps(&mut self) -> Result<Arc<Steps>> {
        let _ = self.drain_save_events();
        self.editor.history_steps(&mut self.steps)
    }

    #[cfg(test)]
    pub(crate) fn reload(&mut self) -> Result<bool> {
        self.refresh()
    }

    pub(crate) fn refresh(&mut self) -> Result<bool> {
        if !self.save_failed {
            if let Some(tx) = &self.writer_tx {
                let (done_tx, done_rx) = channel();
                if tx.send(SaveMsg::Flush(done_tx)).is_ok() {
                    let _ = done_rx.recv();
                }
            }
            let _ = self.drain_save_events();
        }
        let Some(tx) = &self.writer_tx else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = channel();
        if tx
            .send(SaveMsg::ExternalSync {
                epoch: self.epoch,
                reply: reply_tx,
            })
            .is_err()
        {
            return Ok(false);
        }
        let Some(editor) = reply_rx
            .recv()
            .map_err(|_| Error::internal("save worker stopped"))??
        else {
            return Ok(false);
        };
        self.editor = editor;
        self.epoch += 1;
        self.in_flight = 0;
        self.steps = StepsCache::default();
        self.save_failed = false;
        self.unsaved = None;
        Ok(true)
    }

    pub(crate) fn apply(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
    ) -> (Result<Response>, bool) {
        let _ = self.drain_save_events();
        if !envelope.request.is_mutation() {
            let refreshed = match self.in_flight == 0 && !self.save_failed {
                true => self.refresh().unwrap_or(false),
                false => false,
            };
            return (self.editor.apply(envelope, env, playhead), refreshed);
        }
        let was = self.editor.unsaved();
        let result = self.editor.apply(envelope, env, playhead);
        let committed = self.editor.unsaved() != was;
        if committed
            && let Some(pending) = self.editor.take_unsent()
            && let Some(tx) = &self.writer_tx
        {
            let full_retry = self.save_failed;
            if tx
                .send(SaveMsg::Commit(SaveJob {
                    epoch: self.epoch,
                    full_retry,
                    pending,
                }))
                .is_ok()
            {
                self.in_flight += 1;
            }
        }
        (result, committed)
    }

    fn save_left(&mut self) {
        if !self.save_failed {
            if let Some(tx) = &self.writer_tx {
                let (done_tx, done_rx) = channel();
                if tx.send(SaveMsg::Flush(done_tx)).is_ok() {
                    let _ = done_rx.recv();
                }
            }
            let _ = self.drain_save_events();
            if !self.save_failed {
                return;
            }
        }
        self.editor.fail_save();
        let pending = self.editor.full_pending();
        let Some(tx) = &self.writer_tx else {
            return;
        };
        let (done_tx, done_rx) = channel();
        if tx
            .send(SaveMsg::RetryIfUnchanged {
                epoch: self.epoch,
                pending,
                reply: done_tx,
            })
            .is_ok()
            && done_rx.recv().unwrap_or(false)
        {
            let _ = self.drain_save_events();
            self.save_failed = false;
        }
    }

    pub(crate) fn close(&mut self) {
        if self.writer_tx.is_none() {
            return;
        }
        self.save_left();
        if let Some(tx) = self.writer_tx.take() {
            let (done_tx, done_rx) = channel();
            if tx.send(SaveMsg::Close(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
        if let Some(h) = self.writer_handle.take() {
            let _ = h.join();
        }
        let _ = self.drain_save_events();
        self.editor.close_db();
        self.store.close();
    }
}

fn unsaved_warning(saved: &Result<Saved>) -> Option<String> {
    match saved {
        Ok(_) => None,
        Err(e) => Some(format!(
            "the edit isn't saved ({}); the next edit tries again",
            e.message
        )),
    }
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
    use vidcut_project::Error;

    use super::*;

    fn saved() -> Result<Saved> {
        Ok(Saved { compact: false })
    }

    #[test]
    fn a_failed_write_says_the_edit_is_made_but_not_saved() {
        assert_eq!(
            unsaved_warning(&Err(Error::internal("disk full"))).as_deref(),
            Some("the edit isn't saved (disk full); the next edit tries again")
        );
    }

    #[test]
    fn a_clean_save_has_no_warning() {
        assert_eq!(unsaved_warning(&saved()), None);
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
    fn a_save_that_is_left_waits_while_the_file_is_another() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        open.save_failed = true;
        std::fs::write(open.store.path(), "{}").unwrap();
        open.save_left();
        assert!(open.save_failed);
    }

    #[test]
    fn reload_after_own_save_returns_false() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        let (res, _) = open.apply(add, &env, None);
        res.unwrap();
        assert!(!open.reload().unwrap());
    }

    #[test]
    fn reload_sees_external_commit() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let ext = Store::open(open.store.path()).unwrap();
        let add_b =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "b"}}))
                .unwrap();
        ext.transact(|ed| ed.apply(add_b, &env, None)).unwrap();
        assert!(open.reload().unwrap());
        assert_eq!(open.project().bins, vec!["b"]);
    }

    #[test]
    fn close_releases_history_handle_so_replace_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        open.apply(add, &env, None).0.unwrap();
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

    #[test]
    fn save_left_skips_when_another_writer_committed() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add_a =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        open.editor.apply(add_a, &env, None).unwrap();
        open.save_failed = true;
        let ext = Store::open(open.store.path()).unwrap();
        let add_b =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "b"}}))
                .unwrap();
        ext.transact(|ed| ed.apply(add_b, &env, None)).unwrap();
        open.save_left();
        assert!(open.save_failed);
        assert_eq!(ext.load().unwrap().project().bins, vec!["b"]);
    }

    #[test]
    fn queued_edits_coalesce_and_persist_durably_on_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        for name in ["a", "b", "c"] {
            let req = Envelope::from_json(
                serde_json::json!({"method": "bins.add", "params": {"path": name}}),
            )
            .unwrap();
            open.apply(req, &env, None).0.unwrap();
        }
        assert_eq!(open.project().bins, vec!["a", "b", "c"]);
        open.close();
        let loaded = Store::open(&path).unwrap().load().unwrap();
        assert_eq!(loaded.project().bins, vec!["a", "b", "c"]);
        assert_eq!(
            loaded
                .history_steps(&mut StepsCache::default())
                .unwrap()
                .line
                .len(),
            3
        );
    }
}
