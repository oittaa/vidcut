use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use rusqlite::Connection;

use crate::history;
use crate::store::{Loaded, Store, settle, sqlite_err};
use vidcut_base::error::{Error, Result};
use vidcut_commands::history::{Added, HistoryMeta, WriteSlice};
use vidcut_project::model::Project;
use vidcut_system::threads::{Work, spawn};

pub struct Written {
    pub moves: usize,
    pub meta: HistoryMeta,
    pub added: Vec<Added>,
}

pub struct Saved {
    pub no: u64,
    pub result: Result<bool>,
}

pub struct Edited<T> {
    pub result: Result<T>,
    pub changed: bool,
}

#[derive(Default)]
struct Queue {
    editing: bool,
    saving: bool,
    committing: bool,
    failed: bool,
    closed: bool,
    asked: u64,
    edits: Option<(u64, Vec<WriteSlice>)>,
    left: Vec<WriteSlice>,
    written: Vec<Written>,
    saved: Vec<Saved>,
}

#[derive(Default)]
struct Desk {
    queue: Mutex<Queue>,
    turn: Condvar,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait(&self, wait: impl Fn(&Queue) -> bool) -> MutexGuard<'_, Queue> {
        self.turn
            .wait_while(self.lock(), |q| wait(q))
            .unwrap_or_else(|e| e.into_inner())
    }
}

struct Paused(Arc<Desk>);

impl Drop for Paused {
    fn drop(&mut self) {
        self.0.lock().editing = false;
        self.0.turn.notify_all();
    }
}

fn roll_back(conn: &Connection) {
    if !conn.is_autocommit() {
        let _ = conn.execute_batch("ROLLBACK");
    }
}

#[derive(Clone)]
pub struct Saving(Arc<Desk>);

impl Saving {
    pub fn wait(&self) -> bool {
        !self.0.wait(|q| q.saving).failed
    }
}

pub struct LiveFile {
    store: Arc<Store>,
    desk: Arc<Desk>,
    thread: Option<JoinHandle<()>>,
}

impl LiveFile {
    pub fn open(
        path: &Path,
        check: fn(&Path, &Project) -> Result<()>,
        saved: impl Fn() + Send + 'static,
    ) -> Result<(Self, Loaded)> {
        let store = Arc::new(Store::open_owned(path)?);
        let loaded = store.load()?;
        check(store.path(), &loaded.project)?;
        let desk = Arc::new(Desk::default());
        let mut file = Self {
            store: store.clone(),
            desk: desk.clone(),
            thread: None,
        };
        let thread = spawn("vidcut-save", Work::Interactive, move || {
            while save(&store, &desk, &saved) {}
        });
        file.thread = Some(thread.map_err(|e| Error::internal(e.to_string()))?);
        Ok((file, loaded))
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn store_between_saves(&self) -> &Store {
        self.until_saved().wait();
        &self.store
    }

    pub fn untold(&self) -> Option<u64> {
        let q = self.desk.lock();
        (q.saving || !q.saved.is_empty()).then_some(q.asked)
    }

    pub fn failed(&self) -> bool {
        self.desk.lock().failed
    }

    pub fn until_saved(&self) -> Saving {
        Saving(self.desk.clone())
    }

    pub fn saved(&mut self) -> (Vec<Written>, Vec<Saved>) {
        let mut q = self.desk.lock();
        (std::mem::take(&mut q.written), std::mem::take(&mut q.saved))
    }

    fn take_written(&self) -> Vec<Written> {
        std::mem::take(&mut self.desk.lock().written)
    }

    fn pause(&mut self) -> Paused {
        self.desk.wait(|q| q.committing).editing = true;
        Paused(self.desk.clone())
    }

    pub fn read<T>(&mut self, f: impl FnOnce(Vec<Written>) -> T) -> T {
        let _paused = self.pause();
        let written = self.take_written();
        f(written)
    }

    pub fn edit<T>(
        &mut self,
        f: impl FnOnce(Vec<Written>) -> (Result<T>, Vec<WriteSlice>),
    ) -> Result<Edited<T>> {
        let _paused = self.pause();
        let written = self.take_written();
        let (result, slices) = f(written);
        let changed = !slices.is_empty();
        if changed {
            self.give(slices);
        }
        Ok(Edited { result, changed })
    }

    fn give(&mut self, mut slices: Vec<WriteSlice>) {
        let mut q = self.desk.lock();
        let mut queued = std::mem::take(&mut q.left);
        queued.extend(q.edits.take().into_iter().flat_map(|(_, s)| s));
        queued.append(&mut slices);
        q.asked += 1;
        q.saving = true;
        q.edits = Some((q.asked, queued));
        self.desk.turn.notify_all();
    }

    pub fn close(&mut self) -> (Vec<Written>, Vec<Saved>) {
        self.until_saved().wait();
        let (mut written, mut saved) = self.saved();
        if self.failed() {
            let left = std::mem::take(&mut self.desk.lock().left);
            if !left.is_empty() {
                self.give(left);
                self.until_saved().wait();
                let (w, s) = self.saved();
                written.extend(w);
                saved.extend(s);
            }
        }
        self.store.close();
        (written, saved)
    }
}

impl Drop for LiveFile {
    fn drop(&mut self) {
        self.desk.lock().closed = true;
        self.desk.turn.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn begin(conn: &Connection, path: &Path) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|e| sqlite_err(path, e))
}

fn save(store: &Store, desk: &Desk, saved: &impl Fn()) -> bool {
    let mut q = desk.wait(|q| q.edits.is_none() && !q.closed);
    let Some(edits) = q.edits.take() else {
        return false;
    };
    drop(q);
    let conn = store.conn();
    let mut batch = Batch {
        no: edits.0,
        slices: Vec::new(),
        move_count: 0,
        added: Vec::new(),
    };
    let result = match conn.as_ref() {
        Some(conn) => batch.write(store, desk, conn, edits),
        None => Err(Error::internal("the project file is closed")),
    };
    if let Some(conn) = conn.as_ref().filter(|_| result.is_err()) {
        roll_back(conn);
    }
    let mut q = desk.lock();
    (q.committing, q.saving) = (false, false);
    q.failed = result.is_err();
    let result = match result {
        Ok(meta) => {
            let compact = history::due(&meta);
            q.written.push(Written {
                moves: batch.move_count,
                meta,
                added: batch.added,
            });
            Ok(compact)
        }
        Err(e) => {
            q.left = batch.slices;
            if let Some((no, next)) = q.edits.take() {
                q.left.extend(next);
                batch.no = no;
            }
            Err(e)
        }
    };
    q.saved.push(Saved {
        no: batch.no,
        result,
    });
    let idle = !q.editing;
    drop(q);
    desk.turn.notify_all();
    saved();
    if let Some(conn) = conn.as_ref().filter(|_| idle) {
        settle(conn);
    }
    true
}

struct Batch {
    no: u64,
    slices: Vec<WriteSlice>,
    move_count: usize,
    added: Vec<Added>,
}

impl Batch {
    fn write(
        &mut self,
        store: &Store,
        desk: &Desk,
        conn: &Connection,
        mut edits: (u64, Vec<WriteSlice>),
    ) -> Result<HistoryMeta> {
        let path = store.path();
        loop {
            self.no = edits.0;
            let from = self.slices.len();
            self.slices.append(&mut edits.1);
            if conn.is_autocommit() {
                begin(conn, path)?;
            }
            let mut last_meta = None;
            for slice in &self.slices[from..] {
                let (meta, added) = store.write(
                    conn,
                    slice.diff.as_ref(),
                    &slice.project,
                    &slice.moves,
                    slice.generation,
                )?;
                self.move_count += slice.moves.len();
                self.added.extend(added);
                last_meta = Some(meta);
            }
            let mut q = desk.wait(|q| q.editing && q.edits.is_none());
            match q.edits.take() {
                Some(next) => edits = next,
                None => {
                    q.committing = true;
                    drop(q);
                    conn.execute_batch("COMMIT")
                        .map_err(|e| sqlite_err(path, e))?;
                    return match last_meta {
                        Some(meta) => Ok(meta),
                        None => history::HistoryDb::read_meta_in(conn),
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{editor_from_loaded, load_editor, transact_editor};
    use crate::test_support::FakeEnv;
    use vidcut_commands::{Envelope, MediaCommand, Request};
    use vidcut_edit::editor::Editor;
    use vidcut_project::model::Settings;

    fn bin(name: &str) -> Envelope {
        Envelope::new(Request::Media(MediaCommand::BinsAdd {
            path: name.to_string(),
        }))
    }

    fn apply_written(editor: &mut Editor, written: Vec<Written>) {
        for w in written {
            editor.saved(w.moves, &w.meta, w.added);
        }
    }

    fn add(file: &mut LiveFile, editor: &mut Editor, name: &str) {
        let edited = file.edit(|written| {
            apply_written(editor, written);
            let res = editor.apply(bin(name), &FakeEnv::default().settings(), None, 0, |_| {
                Ok(())
            });
            let slices = editor.take_writes();
            (res, slices)
        });
        edited.unwrap().result.unwrap();
        file.until_saved().wait();
    }

    fn with_an_edit_the_disk_refused(dir: &Path) -> (LiveFile, Editor) {
        let path = dir.join("p.vidcut");
        Store::create(&path, &Project::new(Settings::default())).unwrap();
        let (mut file, loaded) =
            LiveFile::open(&path, vidcut_edit::validate::check_loaded, || ()).unwrap();
        let mut editor = editor_from_loaded(loaded);
        let full = "CREATE TEMP TRIGGER full BEFORE INSERT ON meta \
                    BEGIN SELECT RAISE(ABORT, 'disk full'); END;";
        let run = |sql| file.store.conn().as_ref().unwrap().execute_batch(sql);
        run(full).unwrap();
        add(&mut file, &mut editor, "a");
        let run = |sql| file.store.conn().as_ref().unwrap().execute_batch(sql);
        run("DROP TRIGGER full").unwrap();
        let (written, saved) = file.saved();
        apply_written(&mut editor, written);
        assert!(saved[0].result.is_err());
        (file, editor)
    }

    #[test]
    fn the_next_edit_saves_an_edit_the_disk_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (mut file, mut editor) = with_an_edit_the_disk_refused(dir.path());
        add(&mut file, &mut editor, "b");
        let loaded = load_editor(&file.store).unwrap();
        assert_eq!(
            (loaded.project().bins.clone(), loaded.history_counts()),
            (vec!["a".to_string(), "b".into()], (2, 0))
        );
    }

    #[test]
    fn closing_rejects_another_writer_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let (mut file, mut editor) = with_an_edit_the_disk_refused(dir.path());
        let other = Store::open(file.store.path()).unwrap();
        let err = transact_editor(&other, |ed| {
            ed.apply(
                bin("b"),
                &FakeEnv::default().settings(),
                None,
                0,
                |_| Ok(()),
            )
        })
        .err()
        .unwrap();
        assert_eq!(err.code, vidcut_base::error::ErrorCode::Conflict);
        let (written, _) = file.close();
        apply_written(&mut editor, written);
        editor.close_db();
        assert_eq!(load_editor(&other).unwrap().project().bins, ["a"]);
    }
}
