use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use notify::Watcher;
use vidcut_commands::steps::Steps;
use vidcut_commands::{Envelope, ProjectCommand, Request, Response};
use vidcut_core::store::{LiveWriter, SaveBatch, SaveCommit, Saved, SyncSave};
use vidcut_core::{Editor, Env, StepsCache, Store};
use vidcut_project::model::Settings;
use vidcut_project::threads::{Work, spawn};
use vidcut_project::{Error, Project, Result};

use super::Msg;

enum SaveCmd {
    Enqueue {
        epoch: u64,
        batch: SaveBatch,
    },
    Flush {
        reply: Sender<()>,
    },
    SaveLeft {
        epoch: u64,
        batch: Option<SaveBatch>,
        reply: Sender<bool>,
    },
    CheckReload {
        opened: u64,
        reply: Sender<Result<Option<Editor>>>,
    },
    SaveSync {
        batch: Option<SaveBatch>,
        opened: u64,
        reply: Sender<Result<Option<SyncSave>>>,
    },
    Close {
        reply: Sender<()>,
    },
}

enum SaveDone {
    Saved {
        epoch: u64,
        commit: SaveCommit,
        batches: usize,
    },
    Conflict {
        epoch: u64,
        batches: usize,
    },
    Failed {
        epoch: u64,
        error: Error,
        batches: usize,
    },
}

struct Pending {
    epoch: u64,
    batch: SaveBatch,
    batches: usize,
}

struct SaveWorker {
    writer: LiveWriter,
    pending: Option<Pending>,
    done_tx: Sender<SaveDone>,
    inbox: Sender<Msg>,
}

impl SaveWorker {
    fn merge_pending(&mut self, epoch: u64, batch: SaveBatch, batches: usize) {
        match &mut self.pending {
            Some(p) if p.epoch == epoch => {
                p.batch.extend(batch);
                p.batches += batches;
            }
            slot => {
                *slot = Some(Pending {
                    epoch,
                    batch,
                    batches,
                });
            }
        }
    }

    fn flush_pending(&mut self) -> Option<bool> {
        let pending = self.pending.take()?;
        let res = self.writer.save_batch(&pending.batch);
        match res {
            Ok(Some(commit)) => {
                let _ = self.done_tx.send(SaveDone::Saved {
                    epoch: pending.epoch,
                    commit,
                    batches: pending.batches,
                });
                let _ = self.inbox.send(Msg::SaveDone);
                Some(true)
            }
            Ok(None) => {
                self.pending = Some(Pending {
                    batches: 0,
                    ..pending
                });
                let _ = self.done_tx.send(SaveDone::Conflict {
                    epoch: pending.epoch,
                    batches: pending.batches,
                });
                let _ = self.inbox.send(Msg::SaveDone);
                Some(false)
            }
            Err(error) => {
                self.pending = Some(Pending {
                    batches: 0,
                    ..pending
                });
                let _ = self.done_tx.send(SaveDone::Failed {
                    epoch: pending.epoch,
                    error,
                    batches: pending.batches,
                });
                let _ = self.inbox.send(Msg::SaveDone);
                Some(false)
            }
        }
    }

    fn handle_cmd(&mut self, cmd: SaveCmd) -> bool {
        match cmd {
            SaveCmd::Enqueue { .. } => false,
            SaveCmd::Flush { reply } => {
                let _ = self.flush_pending();
                let _ = reply.send(());
                false
            }
            SaveCmd::SaveLeft {
                epoch,
                batch,
                reply,
            } => {
                if let Some(b) = batch {
                    self.merge_pending(epoch, b, 0);
                }
                let ok = match self.flush_pending() {
                    Some(ok) => ok,
                    None => self.writer.is_unchanged().unwrap_or(false),
                };
                let _ = reply.send(ok);
                false
            }
            SaveCmd::CheckReload { opened, reply } => {
                let res = self.writer.reload_if_changed(opened);
                if matches!(res, Ok(Some(_))) {
                    self.pending = None;
                }
                let _ = reply.send(res);
                false
            }
            SaveCmd::SaveSync {
                batch,
                opened,
                reply,
            } => {
                let merged = match (self.pending.take().map(|p| p.batch), batch) {
                    (Some(mut prev), Some(next)) => {
                        prev.extend(next);
                        Some(prev)
                    }
                    (Some(prev), None) => Some(prev),
                    (None, next) => next,
                };
                let Some(merged) = merged else {
                    let _ = reply.send(Ok(None));
                    return false;
                };
                match self.writer.save_or_reload(&merged, opened) {
                    Ok(SyncSave::Saved(commit)) => {
                        let _ = reply.send(Ok(Some(SyncSave::Saved(commit))));
                    }
                    Ok(SyncSave::Stale(editor)) => {
                        let _ = reply.send(Ok(Some(SyncSave::Stale(editor))));
                    }
                    Err(e) => {
                        self.pending = Some(Pending {
                            epoch: 0,
                            batch: merged,
                            batches: 0,
                        });
                        let _ = reply.send(Err(e));
                    }
                }
                false
            }
            SaveCmd::Close { reply } => {
                if self.pending.is_some() {
                    let _ = self.flush_pending();
                }
                self.writer.close();
                let _ = reply.send(());
                true
            }
        }
    }

    fn run(mut self, rx: Receiver<SaveCmd>) {
        while let Ok(first) = rx.recv() {
            match first {
                SaveCmd::Enqueue { epoch, batch } => {
                    self.merge_pending(epoch, batch, 1);
                    let mut deferred = None;
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            SaveCmd::Enqueue { epoch, batch } => {
                                self.merge_pending(epoch, batch, 1);
                            }
                            other => {
                                deferred = Some(other);
                                break;
                            }
                        }
                    }
                    let _ = self.flush_pending();
                    if let Some(cmd) = deferred
                        && self.handle_cmd(cmd)
                    {
                        break;
                    }
                }
                other => {
                    if self.handle_cmd(other) {
                        break;
                    }
                }
            }
        }
    }
}

pub(crate) struct OpenProject {
    pub store: Store,
    pub editor: Editor,
    pub unsaved: Option<String>,
    pub(crate) save_failed: bool,
    opened: u64,
    steps: StepsCache,
    queued_moved: usize,
    in_flight: usize,
    save_gen: u64,
    recheck_after_save: bool,
    worker_tx: Option<Sender<SaveCmd>>,
    worker_join: Option<JoinHandle<()>>,
    completed_rx: Receiver<SaveDone>,
    _watcher: Option<notify::RecommendedWatcher>,
}

pub(crate) struct New {
    pub settings: Settings,
    pub replace: bool,
}

fn needs_db_flush(request: &Request) -> bool {
    matches!(
        request,
        Request::Project(
            ProjectCommand::HistoryGet { since: Some(_), .. }
                | ProjectCommand::HistoryGet {
                    branch: Some(_),
                    ..
                }
        )
    )
}

fn needs_sync_save(request: &Request) -> bool {
    matches!(
        request,
        Request::Project(
            ProjectCommand::HistoryMark { .. }
                | ProjectCommand::HistoryUnmark { .. }
                | ProjectCommand::HistoryRestore { .. }
        )
    )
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
        let store = Store::open(path)?;
        let opened = vidcut_project::when::now_ms();
        let (editor, writer) = store.open_live(opened)?;
        let watcher = watch_project(store.path(), inbox.clone(), || Msg::FileChanged);
        let (cmd_tx, cmd_rx) = channel();
        let (done_tx, completed_rx) = channel();
        let worker = SaveWorker {
            writer,
            pending: None,
            done_tx,
            inbox,
        };
        let worker_join = spawn("vidcut-save", Work::Job, move || worker.run(cmd_rx)).ok();
        Ok(Self {
            store,
            editor,
            unsaved: None,
            save_failed: false,
            opened,
            steps: StepsCache::default(),
            queued_moved: 0,
            in_flight: 0,
            save_gen: 0,
            recheck_after_save: false,
            worker_tx: Some(cmd_tx),
            worker_join,
            completed_rx,
            _watcher: watcher,
        })
    }

    pub(crate) fn project(&self) -> &Project {
        self.editor.project()
    }

    pub(crate) fn project_arc(&self) -> Arc<Project> {
        self.editor.project_arc()
    }

    pub(crate) fn steps(&mut self) -> Result<Arc<Steps>> {
        let _ = self.drain_done();
        self.editor.history_steps(&mut self.steps)
    }

    pub(crate) fn drain_done(&mut self) -> Result<bool> {
        while let Ok(done) = self.completed_rx.try_recv() {
            match done {
                SaveDone::Saved {
                    epoch,
                    commit,
                    batches,
                } => {
                    if epoch != self.save_gen {
                        continue;
                    }
                    let (saved, consumed) = self.editor.apply_save_commit(&self.store, commit);
                    self.queued_moved = self.queued_moved.saturating_sub(consumed);
                    self.in_flight = self.in_flight.saturating_sub(batches);
                    self.save_failed = false;
                    self.unsaved = None;
                    if let Some(steps) = &saved.steps {
                        steps.apply(&mut self.steps, self.store.path());
                    }
                    if saved.compact {
                        let store = self.store.clone();
                        let _ = spawn("vidcut-history", Work::Job, move || store.compact());
                    }
                }
                SaveDone::Conflict { epoch, batches } => {
                    if epoch != self.save_gen {
                        continue;
                    }
                    self.in_flight = self.in_flight.saturating_sub(batches);
                    self.save_failed = true;
                    self.unsaved =
                        unsaved_warning(&Err(Error::conflict("the project file changed on disk")));
                }
                SaveDone::Failed {
                    epoch,
                    error,
                    batches,
                } => {
                    if epoch != self.save_gen {
                        continue;
                    }
                    self.in_flight = self.in_flight.saturating_sub(batches);
                    self.save_failed = true;
                    self.unsaved = unsaved_warning(&Err(error));
                }
            }
        }
        if self.in_flight == 0 && self.recheck_after_save {
            self.recheck_after_save = false;
            return self.reload_now();
        }
        Ok(false)
    }

    pub(crate) fn flush(&mut self) {
        let _ = self.drain_done();
        if self.in_flight == 0 && !self.save_failed {
            return;
        }
        if let Some(tx) = &self.worker_tx {
            let (reply_tx, reply_rx) = channel();
            if tx.send(SaveCmd::Flush { reply: reply_tx }).is_ok() {
                let _ = reply_rx.recv();
            }
        }
        let _ = self.drain_done();
    }

    fn reload_now(&mut self) -> Result<bool> {
        let Some(tx) = self.worker_tx.clone() else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = channel();
        tx.send(SaveCmd::CheckReload {
            opened: self.opened,
            reply: reply_tx,
        })
        .map_err(|_| Error::internal("save worker stopped"))?;
        let refreshed = reply_rx
            .recv()
            .map_err(|_| Error::internal("save worker stopped"))??;
        let Some(editor) = refreshed else {
            return Ok(false);
        };
        self.reset_editor(editor);
        Ok(true)
    }

    fn reset_editor(&mut self, mut editor: Editor) {
        editor.opened_at(self.opened);
        self.editor = editor;
        self.steps = StepsCache::default();
        self.save_failed = false;
        self.unsaved = None;
        self.queued_moved = 0;
        self.in_flight = 0;
        self.recheck_after_save = false;
        self.save_gen += 1;
    }

    pub(crate) fn on_file_changed(&mut self) -> Result<bool> {
        if self.drain_done()? {
            return Ok(true);
        }
        if self.in_flight > 0 {
            self.recheck_after_save = true;
            return Ok(false);
        }
        self.reload_now()
    }

    #[cfg(test)]
    pub(crate) fn reload(&mut self) -> Result<bool> {
        self.flush();
        self.reload_now()
    }

    #[cfg(test)]
    pub(crate) fn apply(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
    ) -> (Result<Response>, bool) {
        self.apply_with(envelope, env, playhead, false)
    }

    pub(crate) fn apply_with(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
        async_save: bool,
    ) -> (Result<Response>, bool) {
        let _ = self.drain_done();
        if !envelope.request.is_mutation() {
            if needs_db_flush(&envelope.request) {
                self.flush();
            }
            let refreshed = if self.in_flight == 0 {
                self.reload_now().unwrap_or(false)
            } else {
                false
            };
            return (self.editor.apply(envelope, env, playhead), refreshed);
        }
        if async_save && !needs_sync_save(&envelope.request) {
            let result = self.editor.apply(envelope, env, playhead);
            if let Some((batch, next_queued)) = self.editor.save_batch_from(self.queued_moved)
                && let Some(tx) = &self.worker_tx
            {
                self.queued_moved = next_queued;
                self.in_flight += 1;
                if tx
                    .send(SaveCmd::Enqueue {
                        epoch: self.save_gen,
                        batch,
                    })
                    .is_err()
                {
                    self.in_flight -= 1;
                    self.save_failed = true;
                    self.unsaved = unsaved_warning(&Err(Error::internal("save worker stopped")));
                }
                return (result, true);
            }
            return (result, false);
        }
        self.flush();
        let refreshed = match self.reload_now() {
            Ok(r) => r,
            Err(e) => return (Err(e), false),
        };
        let result = self.editor.apply(envelope.clone(), env, playhead);
        let batch = self.editor.save_batch_from(self.queued_moved);
        if batch.is_none() && !self.save_failed {
            return (result, refreshed);
        }
        let Some(tx) = self.worker_tx.clone() else {
            return (result, refreshed);
        };
        let (reply_tx, reply_rx) = channel();
        let send_err = tx
            .send(SaveCmd::SaveSync {
                batch: batch.map(|(b, _)| b),
                opened: self.opened,
                reply: reply_tx,
            })
            .err()
            .map(|_| Error::internal("save worker stopped"));
        let sync_res = match send_err {
            Some(e) => Err(e),
            None => reply_rx
                .recv()
                .map_err(|_| Error::internal("save worker stopped"))
                .and_then(|r| r),
        };
        match sync_res {
            Ok(Some(SyncSave::Saved(commit))) => {
                self.apply_sync_commit(commit);
                (result, true)
            }
            Ok(Some(SyncSave::Stale(fresh))) => {
                self.reset_editor(*fresh);
                let retry_result = self.editor.apply(envelope, env, playhead);
                let retry_batch = self.editor.save_batch_from(0);
                if let Some((b, _)) = retry_batch {
                    let (r_tx, r_rx) = channel();
                    if tx
                        .send(SaveCmd::SaveSync {
                            batch: Some(b),
                            opened: self.opened,
                            reply: r_tx,
                        })
                        .is_ok()
                        && let Ok(Ok(Some(SyncSave::Saved(commit)))) = r_rx.recv()
                    {
                        self.apply_sync_commit(commit);
                    }
                }
                (retry_result, true)
            }
            Ok(None) => (result, true),
            Err(e) => {
                self.queued_moved = self.editor.save_batch_from(0).map_or(0, |(_, n)| n);
                self.save_failed = true;
                self.unsaved = unsaved_warning(&Err(e));
                (result, true)
            }
        }
    }

    fn apply_sync_commit(&mut self, commit: SaveCommit) {
        let (saved, _) = self.editor.apply_save_commit(&self.store, commit);
        self.queued_moved = 0;
        self.save_failed = false;
        self.unsaved = None;
        if let Some(steps) = &saved.steps {
            steps.apply(&mut self.steps, self.store.path());
        }
        if saved.compact {
            let store = self.store.clone();
            let _ = spawn("vidcut-history", Work::Job, move || store.compact());
        }
    }

    fn save_left(&mut self) {
        self.flush();
        if !self.save_failed {
            return;
        }
        let batch = self
            .editor
            .save_batch_from(self.queued_moved)
            .map(|(b, n)| {
                self.queued_moved = n;
                b
            });
        let saved = if let Some(tx) = &self.worker_tx {
            let (reply_tx, reply_rx) = channel();
            if tx
                .send(SaveCmd::SaveLeft {
                    epoch: self.save_gen,
                    batch,
                    reply: reply_tx,
                })
                .is_ok()
            {
                reply_rx.recv().unwrap_or(false)
            } else {
                false
            }
        } else {
            false
        };
        let _ = self.drain_done();
        self.save_failed = !saved;
    }

    pub(crate) fn close(&mut self) {
        self.save_left();
        if let Some(tx) = self.worker_tx.take() {
            let (reply_tx, reply_rx) = channel();
            if tx.send(SaveCmd::Close { reply: reply_tx }).is_ok() {
                let _ = reply_rx.recv();
            }
        }
        if let Some(join) = self.worker_join.take() {
            let _ = join.join();
        }
        let _ = self.drain_done();
        self.editor.close_db();
        self.store.close();
    }
}

impl Drop for OpenProject {
    fn drop(&mut self) {
        self.close();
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
        Ok(Saved {
            compact: false,
            steps: None,
        })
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
    fn coalesced_async_saves_commit_and_update_steps_on_flush() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        for name in ["a", "b", "c"] {
            let add = Envelope::from_json(serde_json::json!({
                "method": "bins.add",
                "params": {"path": name}
            }))
            .unwrap();
            let (res, changed) = open.apply_with(add, &env, None, true);
            res.unwrap();
            assert!(changed);
        }
        assert_eq!(open.project().bins, vec!["a", "b", "c"]);
        assert_eq!(open.steps().unwrap().done, 3);
        open.flush();
        assert_eq!(open.store.rev().unwrap(), 3);
        assert_eq!(open.steps().unwrap().done, 3);
        let ext = Store::open(open.store.path()).unwrap();
        assert_eq!(ext.load().unwrap().project().bins, vec!["a", "b", "c"]);
    }

    #[test]
    fn async_save_close_persists_edits_and_releases_handles_for_replace() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "x"}}))
                .unwrap();
        open.apply_with(add, &env, None, true).0.unwrap();
        let path = open.store.path().to_path_buf();
        open.close();

        let (inbox, _) = std::sync::mpsc::channel();
        let mut reopened = OpenProject::open(&path, None, inbox).unwrap();
        assert_eq!(reopened.project().bins, vec!["x"]);
        reopened.close();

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
    fn file_changed_while_save_in_flight_reloads_after_save_settles() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path());
        let add =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "a"}}))
                .unwrap();
        open.apply_with(add, &env, None, true).0.unwrap();
        let _ = open.on_file_changed().unwrap();
        open.flush();
        assert_eq!(open.in_flight, 0);
        assert_eq!(open.store.rev().unwrap(), 1);

        let ext = Store::open(open.store.path()).unwrap();
        let add_b =
            Envelope::from_json(serde_json::json!({"method": "bins.add", "params": {"path": "b"}}))
                .unwrap();
        ext.transact(|ed| ed.apply(add_b, &env, None)).unwrap();
        assert!(open.on_file_changed().unwrap());
        assert_eq!(open.project().bins, vec!["a", "b"]);
    }
}
