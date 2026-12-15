use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use notify::Watcher;
use vidcut_commands::steps::{Call, Steps};
use vidcut_commands::{Envelope, ProjectCommand, Request, Response};
use vidcut_core::store::{FileId, Saved};
use vidcut_core::{BatchOutcome, Editor, Env, PendingSave, SaveAck, StepsCache, Store};
use vidcut_project::model::Settings;
use vidcut_project::shared::Shared;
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
        pending: PendingSave,
        reply: Sender<bool>,
    },
    Flush(Sender<()>),
    CheckExternal,
    ExternalSync {
        reply: Sender<Result<Option<Editor>>>,
    },
    Close(Sender<()>),
    #[cfg(test)]
    FailNext(usize),
    #[cfg(test)]
    Hold(Receiver<()>),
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
    ExternalDetected,
    ExternalError {
        error: Error,
    },
}

pub(super) struct SaveDrain {
    pub warning: Option<String>,
    pub external_reloaded: bool,
}

impl SaveDrain {
    fn merge(&mut self, other: Self) {
        if other.warning.is_some() {
            self.warning = other.warning;
        }
        self.external_reloaded |= other.external_reloaded;
    }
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
    #[cfg(test)]
    fail_next: usize,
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
                SaveMsg::RetryIfUnchanged { pending, reply } => {
                    for m in &pending.moved {
                        m.resolve();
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
                        Ok(BatchOutcome::Saved(mut ack)) => {
                            self.saved_state = Some(pending.project);
                            self.base_generation = ack.db_generation();
                            if ack.compact()
                                && let Ok(Some(g)) = self.store.compact_live(
                                    &mut self.file_id,
                                    &mut self.data_version,
                                    &mut ack,
                                )
                            {
                                self.base_generation = g;
                            }
                            self.store.settle_live();
                            self.needs_settle = false;
                            self.halted = false;
                            let _ = self.events.send(SaveEvent::Committed {
                                epoch: u64::MAX,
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
                SaveMsg::CheckExternal => {
                    match self
                        .store
                        .has_external_change(&self.file_id, self.data_version)
                    {
                        Ok(true) => self.emit(SaveEvent::ExternalDetected),
                        Ok(false) => {}
                        Err(error) => self.emit(SaveEvent::ExternalError { error }),
                    }
                }
                SaveMsg::ExternalSync { reply } => {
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
                #[cfg(test)]
                SaveMsg::FailNext(n) => {
                    self.fail_next = n;
                }
                #[cfg(test)]
                SaveMsg::Hold(gate) => {
                    let _ = gate.recv();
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
        #[cfg(test)]
        if self.fail_next > 0 {
            self.fail_next -= 1;
            self.halted = true;
            self.emit(SaveEvent::Failed {
                epoch,
                jobs,
                error: Error::internal("simulated write failure"),
            });
            return;
        }
        for m in moved {
            m.resolve();
        }
        match self.store.save_batch(
            &mut self.file_id,
            &mut self.data_version,
            self.saved_state.as_ref(),
            self.base_generation,
            &project,
            moved,
            moved_count,
        ) {
            Ok(BatchOutcome::Saved(mut ack)) => {
                self.saved_state = Some(project);
                self.base_generation = ack.db_generation();
                self.needs_settle = true;
                if ack.compact()
                    && let Ok(Some(g)) =
                        self.store
                            .compact_live(&mut self.file_id, &mut self.data_version, &mut ack)
                {
                    self.base_generation = g;
                }
                self.emit(SaveEvent::Committed { epoch, jobs, ack });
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
    opened: u64,
    external_pending: bool,
    external_conflict: bool,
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
            #[cfg(test)]
            fail_next: 0,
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
            opened,
            external_pending: false,
            external_conflict: false,
            steps: StepsCache::default(),
            _watcher: watcher,
            writer_tx: Some(writer_tx),
            writer_handle: Some(writer_handle),
            ack_rx,
            epoch: 0,
            in_flight: 0,
        })
    }

    pub(crate) fn reopen_writer(&mut self, inbox: Sender<Msg>) -> Result<()> {
        if self.writer_tx.is_some() {
            return Ok(());
        }
        let (file_id, data_version) = self.store.open_live_version()?;
        let (writer_tx, writer_rx) = channel();
        let (ack_tx, ack_rx) = channel();
        let worker = SaveWorker {
            store: Arc::clone(&self.store),
            file_id,
            data_version,
            saved_state: self.editor.saved_state().cloned(),
            base_generation: self.editor.db_generation(),
            opened: self.opened,
            needs_settle: false,
            halted: self.save_failed,
            #[cfg(test)]
            fail_next: 0,
            inbox,
            events: ack_tx,
        };
        let writer_handle = spawn("vidcut-save", Work::Job, move || worker.run(writer_rx))
            .map_err(|e| Error::internal(format!("failed to start save worker: {e}")))?;
        self.ack_rx = ack_rx;
        self.writer_tx = Some(writer_tx);
        self.writer_handle = Some(writer_handle);
        self.in_flight = 0;
        Ok(())
    }

    pub(crate) fn has_in_flight(&self) -> bool {
        self.in_flight > 0
    }

    pub(crate) fn flush_saves(&mut self) -> SaveDrain {
        if let Some(tx) = &self.writer_tx {
            let (done_tx, done_rx) = channel();
            if tx.send(SaveMsg::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
        self.drain_save_events()
    }

    fn sync_external(&mut self) -> Result<bool> {
        let Some(tx) = &self.writer_tx else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = channel();
        if tx.send(SaveMsg::ExternalSync { reply: reply_tx }).is_err() {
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
        self.external_conflict = false;
        self.external_pending = false;
        self.unsaved = None;
        Ok(true)
    }

    pub(crate) fn drain_save_events(&mut self) -> SaveDrain {
        let mut warning = None;
        let mut external_reloaded = false;
        while let Ok(ev) = self.ack_rx.try_recv() {
            match ev {
                SaveEvent::Committed { epoch, jobs, ack }
                    if epoch == self.epoch || epoch == u64::MAX =>
                {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = false;
                    self.external_conflict = false;
                    self.unsaved = None;
                    self.editor.ack_saved(*ack);
                    self.editor.advance_steps_cache(&mut self.steps);
                }
                SaveEvent::Skipped { epoch, jobs } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.editor.fail_save();
                }
                SaveEvent::Failed { epoch, jobs, error } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = true;
                    self.external_conflict = false;
                    self.editor.fail_save();
                    let msg = unsaved_warning(&Err(error));
                    self.unsaved = msg.clone();
                    warning = msg;
                }
                SaveEvent::ExternalConflict { epoch, jobs } if epoch == self.epoch => {
                    self.in_flight = self.in_flight.saturating_sub(jobs);
                    self.save_failed = true;
                    self.external_conflict = true;
                    self.external_pending = true;
                    self.editor.fail_save();
                    let msg = Some(
                        "the project file changed outside vidcut; reloading from disk".to_string(),
                    );
                    self.unsaved = msg.clone();
                    warning = msg;
                }
                SaveEvent::ExternalDetected => {
                    self.external_pending = true;
                }
                SaveEvent::ExternalError { error } => {
                    warning = Some(format!("reloading the project: {}", error.message));
                }
                _ => {}
            }
        }
        if self.external_pending
            && self.in_flight == 0
            && (!self.save_failed || self.external_conflict)
        {
            let was_conflict = self.external_conflict;
            self.external_pending = false;
            match self.sync_external() {
                Ok(true) => {
                    external_reloaded = true;
                    if was_conflict {
                        warning = Some(
                            "the project file changed outside vidcut; reloaded from disk and discarded unsaved edits"
                                .to_string(),
                        );
                    }
                }
                Ok(false) => {
                    if was_conflict {
                        self.external_conflict = false;
                    }
                }
                Err(error) => {
                    let msg = if was_conflict {
                        format!(
                            "the project file changed outside vidcut, and reloading failed ({})",
                            error.message
                        )
                    } else {
                        format!("reloading the project: {}", error.message)
                    };
                    if was_conflict {
                        self.unsaved = Some(msg.clone());
                    }
                    warning = Some(msg);
                }
            }
        }
        SaveDrain {
            warning,
            external_reloaded,
        }
    }

    pub(crate) fn check_external(&mut self) -> SaveDrain {
        let drain = self.drain_save_events();
        if let Some(tx) = &self.writer_tx {
            let _ = tx.send(SaveMsg::CheckExternal);
        }
        drain
    }

    pub(crate) fn project(&self) -> &Project {
        self.editor.project()
    }

    pub(crate) fn steps_drained(&mut self) -> (Result<Arc<Steps>>, SaveDrain) {
        let mut drain = self.drain_save_events();
        if self.in_flight > 0 && !self.editor.can_steps_from_cache(&self.steps) {
            drain.merge(self.flush_saves());
        }
        (self.editor.history_steps(&mut self.steps), drain)
    }

    #[cfg(test)]
    pub(crate) fn steps(&mut self) -> Result<Arc<Steps>> {
        self.steps_drained().0
    }

    #[cfg(test)]
    pub(crate) fn reload(&mut self) -> Result<bool> {
        self.refresh()
    }

    pub(crate) fn refresh(&mut self) -> Result<bool> {
        let mut reloaded = if !self.save_failed && self.in_flight > 0 {
            self.flush_saves().external_reloaded
        } else {
            self.drain_save_events().external_reloaded
        };
        if self.sync_external()? {
            reloaded = true;
        }
        Ok(reloaded)
    }

    #[cfg(test)]
    pub(crate) fn apply(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
    ) -> (Result<Response>, bool) {
        self.apply_ref(&envelope, env, playhead, None)
    }

    pub(crate) fn apply_ref(
        &mut self,
        envelope: &Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
        call: Option<Shared<Call>>,
    ) -> (Result<Response>, bool) {
        let drained = self.drain_save_events();
        let mut external_reloaded = drained.external_reloaded;
        if let Some(w) = drained.warning {
            self.unsaved = Some(w);
        }
        if !envelope.request.is_mutation() {
            if self.in_flight > 0
                && matches!(
                    envelope.request,
                    Request::Project(ProjectCommand::HistoryGet { .. })
                )
            {
                let d = self.flush_saves();
                external_reloaded |= d.external_reloaded;
                if let Some(w) = d.warning {
                    self.unsaved = Some(w);
                }
            }
            let refreshed = match self.in_flight == 0 && !self.save_failed {
                true => self.refresh().unwrap_or(false),
                false => false,
            };
            return (
                self.editor.apply_ref(envelope, env, playhead, None),
                refreshed || external_reloaded,
            );
        }
        if self.in_flight > 0 && self.needs_history_flush(&envelope.request) {
            let d = self.flush_saves();
            external_reloaded |= d.external_reloaded;
            if let Some(w) = d.warning {
                self.unsaved = Some(w);
            }
        }
        let was = self.editor.unsaved();
        let result = self.editor.apply_ref(envelope, env, playhead, call);
        let committed = self.editor.unsaved() != was;
        if committed {
            let full_retry = self.save_failed && self.in_flight == 0;
            if full_retry {
                self.editor.fail_save();
            }
            if let Some(pending) = self.editor.take_unsent() {
                let sent = self.writer_tx.as_ref().is_some_and(|tx| {
                    tx.send(SaveMsg::Commit(SaveJob {
                        epoch: self.epoch,
                        full_retry,
                        pending,
                    }))
                    .is_ok()
                });
                if sent {
                    self.in_flight += 1;
                } else {
                    self.save_failed = true;
                    self.editor.fail_save();
                    self.unsaved = unsaved_warning(&Err(Error::internal("save worker is closed")));
                }
            }
        }
        (result, committed || external_reloaded)
    }

    fn needs_history_flush(&self, req: &Request) -> bool {
        match req {
            Request::Project(
                ProjectCommand::HistoryMark { .. }
                | ProjectCommand::HistoryUnmark { .. }
                | ProjectCommand::HistoryRevert { .. }
                | ProjectCommand::HistoryRestore { .. },
            ) => true,
            Request::Project(ProjectCommand::HistoryUndo { steps }) => {
                !self.editor.can_step_from_snapshots(*steps, true)
            }
            Request::Project(ProjectCommand::HistoryRedo { steps }) => {
                !self.editor.can_step_from_snapshots(*steps, false)
            }
            Request::Project(ProjectCommand::HistoryGo { step }) => {
                !self.editor.can_go_from_snapshots(*step)
            }
            _ => false,
        }
    }

    fn save_left(&mut self) {
        if !self.save_failed {
            let _ = self.flush_saves();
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
        self.in_flight = 0;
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

    #[test]
    fn apply_with_closed_writer_warns_and_reopen_writer_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        open.close();
        let req =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "x"}}))
                .unwrap();
        open.apply(req, &env, None).0.unwrap();
        assert!(open.save_failed);
        assert!(open.unsaved.is_some());
        let (inbox, _) = std::sync::mpsc::channel();
        open.reopen_writer(inbox).unwrap();
        open.close();
        let loaded = Store::open(&path).unwrap().load().unwrap();
        assert_eq!(loaded.project().bins, vec!["x"]);
    }

    #[test]
    fn external_change_during_edit_reloads_and_unblocks_future_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let ext = Store::open(&path).unwrap();
        let ext_req = Envelope::from_json(
            serde_json::json!({"method": "bins.add", "params": {"path": "ext"}}),
        )
        .unwrap();
        ext.transact(|e| e.apply(ext_req, &env, None)).unwrap();
        let local_req = Envelope::from_json(
            serde_json::json!({"method": "bins.add", "params": {"path": "loc"}}),
        )
        .unwrap();
        open.apply(local_req, &env, None).0.unwrap();
        let drain = open.flush_saves();
        assert!(drain.external_reloaded);
        assert!(!open.save_failed);
        assert_eq!(open.project().bins, vec!["ext"]);
        let after_req = Envelope::from_json(
            serde_json::json!({"method": "bins.add", "params": {"path": "ok"}}),
        )
        .unwrap();
        open.apply(after_req, &env, None).0.unwrap();
        open.close();
        assert_eq!(ext.load().unwrap().project().bins, vec!["ext", "ok"]);
    }

    #[test]
    fn second_failed_save_preserves_order_and_all_steps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add = |p: &str| {
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": p}}))
                .unwrap()
        };
        open.apply(add("a"), &env, None).0.unwrap();
        let _ = open.flush_saves();
        open.writer_tx
            .as_ref()
            .unwrap()
            .send(SaveMsg::FailNext(2))
            .unwrap();
        open.apply(add("b"), &env, None).0.unwrap();
        let _ = open.flush_saves();
        assert!(open.save_failed);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        open.writer_tx
            .as_ref()
            .unwrap()
            .send(SaveMsg::Hold(gate_rx))
            .unwrap();
        open.apply(add("c"), &env, None).0.unwrap();
        let (sep_tx, _sep_rx) = std::sync::mpsc::channel();
        open.writer_tx
            .as_ref()
            .unwrap()
            .send(SaveMsg::Flush(sep_tx))
            .unwrap();
        open.apply(add("d"), &env, None).0.unwrap();
        drop(gate_tx);
        let _ = open.flush_saves();
        assert!(open.save_failed);
        open.apply(add("e"), &env, None).0.unwrap();
        let _ = open.flush_saves();
        assert!(!open.save_failed);
        open.close();
        let loaded = Store::open(&path).unwrap().load().unwrap();
        assert_eq!(loaded.project().bins, vec!["a", "b", "c", "d", "e"]);
        let steps = loaded.history_steps(&mut StepsCache::default()).unwrap();
        assert_eq!(steps.line.len(), 5);
    }

    #[test]
    fn async_history_reads_do_not_double_count_in_flight_steps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add = |p: &str| {
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": p}}))
                .unwrap()
        };
        open.apply(add("a"), &env, None).0.unwrap();
        open.apply(add("b"), &env, None).0.unwrap();
        open.close();
        let (inbox, _) = std::sync::mpsc::channel();
        let mut reopened = OpenProject::open(&path, None, inbox).unwrap();
        reopened.apply(add("c"), &env, None).0.unwrap();
        assert_eq!(reopened.steps().unwrap().line.len(), 3);
        let _ = reopened.flush_saves();
        assert_eq!(reopened.steps().unwrap().line.len(), 3);
        reopened.apply(add("d"), &env, None).0.unwrap();
        let get = Envelope::from_json(serde_json::json!({"method": "history.get"})).unwrap();
        let listed = reopened.apply(get, &env, None).0.unwrap();
        assert_eq!(listed.result["steps"].as_array().unwrap().len(), 4);
        let undo = Envelope::from_json(
            serde_json::json!({"method": "history.undo", "params": {"steps": 3}}),
        )
        .unwrap();
        reopened.apply(undo, &env, None).0.unwrap();
        assert_eq!(reopened.project().bins, vec!["a"]);
    }
}
