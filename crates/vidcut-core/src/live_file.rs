use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;

use rusqlite::Connection;

use crate::history;
use crate::store::{
    FileId, Loaded, Store, Unsaved, open_conn, query_data_version, settle, sqlite_err,
};
use vidcut_base::error::{Error, Result};
use vidcut_commands::history::{Added, HistoryMeta, Moved};
use vidcut_project::model::Project;
use vidcut_system::threads::{Work, spawn};

pub struct PendingSave {
    pub project: Project,
    pub moves: Vec<Moved>,
    pub generation: u64,
}

struct Edits {
    no: u64,
    pending: PendingSave,
}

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
    pub refreshed: bool,
}

#[derive(Default)]
struct Queue {
    editing: bool,
    saving: bool,
    committing: bool,
    failed: bool,
    look_again: bool,
    closed: bool,
    asked: u64,
    edits: Option<Edits>,
    left: Vec<Moved>,
    in_file: Option<Project>,
    version: Option<i64>,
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

struct Locked<'a> {
    conn: MutexGuard<'a, Option<Connection>>,
    keep: bool,
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.as_ref().filter(|_| !self.keep) {
            roll_back(conn);
        }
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
    id: Option<FileId>,
    check: fn(&Path, &Project) -> Result<()>,
    thread: Option<JoinHandle<()>>,
}

impl LiveFile {
    pub fn open(
        path: &Path,
        check: fn(&Path, &Project) -> Result<()>,
        saved: impl Fn() + Send + 'static,
    ) -> Result<(Self, Loaded)> {
        let store = Arc::new(Store::open(path)?);
        let desk = Arc::new(Desk::default());
        let mut file = Self {
            store: store.clone(),
            desk: desk.clone(),
            id: None,
            check,
            thread: None,
        };
        let loaded = file
            .newer(&mut store.conn())?
            .ok_or_else(|| Error::internal("the project was already read"))?;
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

    fn pause(&mut self) -> (Paused, Vec<Written>) {
        self.desk.wait(|q| q.committing).editing = true;
        let written = self.take_written();
        (Paused(self.desk.clone()), written)
    }

    pub fn read<T>(&mut self, f: impl FnOnce(Vec<Written>) -> T) -> T {
        let (_paused, written) = self.pause();
        f(written)
    }

    pub fn refresh(&mut self) -> Result<(Vec<Written>, Option<Loaded>)> {
        {
            let mut q = self.desk.lock();
            if q.saving {
                return Ok((Vec::new(), None));
            }
            q.look_again = true;
        }
        let store = self.store.clone();
        let mut conn = match store.try_conn() {
            Ok(conn) => conn,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok((Vec::new(), None)),
        };
        self.desk.lock().look_again = false;
        let written = self.take_written();
        let newer = self.newer(&mut conn)?;
        Ok((written, newer))
    }

    fn connect<'a>(&mut self, conn: &'a mut Option<Connection>) -> Result<&'a Connection> {
        let id = self.store.file_id();
        if self.id != id {
            *conn = None;
            self.id = id;
        }
        if conn.is_none() {
            *conn = Some(open_conn(self.store.path())?);
            self.desk.lock().version = None;
        }
        Ok(conn.as_ref().expect("connection opened"))
    }

    fn newer(&mut self, conn: &mut Option<Connection>) -> Result<Option<Loaded>> {
        let store = self.store.clone();
        let conn = self.connect(conn)?;
        store.read_in(conn, |conn| self.load_newer(conn))
    }

    fn load_newer(&mut self, conn: &Connection) -> Result<Option<Loaded>> {
        let version = query_data_version(conn, self.store.path())?;
        if self.desk.lock().version == Some(version) {
            return Ok(None);
        }
        let loaded = self.store.load_in(conn)?;
        (self.check)(self.store.path(), &loaded.project)?;
        let in_file = (!loaded.meta.external_dirty).then(|| loaded.project.clone());
        let mut q = self.desk.lock();
        q.version = Some(version);
        q.in_file = in_file;
        q.left = Vec::new();
        q.failed = false;
        Ok(Some(loaded))
    }

    fn lock<'a>(&mut self, store: &'a Store) -> Result<(Locked<'a>, Option<Loaded>)> {
        let mut locked = Locked {
            conn: store.conn(),
            keep: false,
        };
        let conn = self.connect(&mut locked.conn)?;
        begin(conn, store.path())?;
        let newer = self.load_newer(conn)?;
        Ok((locked, newer))
    }

    pub fn edit<T>(
        &mut self,
        f: impl FnOnce(Vec<Written>, Option<Loaded>) -> (Result<T>, Option<PendingSave>),
    ) -> Result<Edited<T>> {
        let (_paused, written) = self.pause();
        let store = self.store.clone();
        let (mut locked, mut newer) = (None, None);
        if !self.desk.lock().saving {
            let (lock, loaded) = self.lock(&store)?;
            (locked, newer) = (Some(lock), loaded);
        }
        let refreshed = newer.is_some();
        let (result, pending) = f(written, newer);
        let changed = pending.is_some();
        if let Some(pending) = pending {
            self.give(pending, locked.take());
        }
        Ok(Edited {
            result,
            changed,
            refreshed,
        })
    }

    fn give(&mut self, mut pending: PendingSave, locked: Option<Locked<'_>>) {
        if let Some(mut locked) = locked {
            locked.keep = true;
        }
        let mut q = self.desk.lock();
        let mut moves = std::mem::take(&mut q.left);
        moves.extend(q.edits.take().into_iter().flat_map(|e| e.pending.moves));
        moves.append(&mut pending.moves);
        pending.moves = moves;
        q.asked += 1;
        q.saving = true;
        q.edits = Some(Edits {
            no: q.asked,
            pending,
        });
        self.desk.turn.notify_all();
    }

    pub fn close(&mut self, retry: impl FnOnce() -> PendingSave) -> (Vec<Written>, Vec<Saved>) {
        self.until_saved().wait();
        let (mut written, mut saved) = self.saved();
        let store = self.store.clone();
        if self.failed()
            && let Ok((locked, None)) = self.lock(&store)
        {
            self.give(retry(), Some(locked));
            self.until_saved().wait();
            let (w, s) = self.saved();
            written.extend(w);
            saved.extend(s);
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
    let (in_file, version) = (q.in_file.clone(), q.version);
    drop(q);
    let conn = store.conn();
    let mut batch = Batch {
        no: edits.no,
        in_file,
        moves: Vec::new(),
        added: Vec::new(),
    };
    let result = match conn.as_ref() {
        Some(conn) => batch.write(store, desk, (conn, version), edits),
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
            q.in_file = batch.in_file;
            q.written.push(Written {
                moves: batch.moves.len(),
                meta,
                added: batch.added,
            });
            Ok(compact)
        }
        Err(e) => {
            q.left = batch.moves;
            if let Some(next) = q.edits.take() {
                q.left.extend(next.pending.moves);
                batch.no = next.no;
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
    drop(conn);
    if std::mem::take(&mut desk.lock().look_again) {
        saved();
    }
    true
}

struct Batch {
    no: u64,
    in_file: Option<Project>,
    moves: Vec<Moved>,
    added: Vec<Added>,
}

impl Batch {
    fn write(
        &mut self,
        store: &Store,
        desk: &Desk,
        (conn, version): (&Connection, Option<i64>),
        mut edits: Edits,
    ) -> Result<HistoryMeta> {
        let path = store.path();
        loop {
            self.no = edits.no;
            let from = self.moves.len();
            self.moves.append(&mut edits.pending.moves);
            if conn.is_autocommit() {
                begin(conn, path)?;
                if version != Some(query_data_version(conn, path)?) {
                    return Err(Error::conflict("the project file changed meanwhile"));
                }
            }
            let unsaved = Unsaved {
                project: &edits.pending.project,
                moves: &self.moves[from..],
                generation: edits.pending.generation,
            };
            let (meta, added) = store.write(conn, self.in_file.as_ref(), &unsaved)?;
            self.added.extend(added);
            self.in_file = Some(edits.pending.project);
            let mut q = desk.wait(|q| q.editing && q.edits.is_none());
            match q.edits.take() {
                Some(next) => edits = next,
                None => {
                    q.committing = true;
                    drop(q);
                    conn.execute_batch("COMMIT")
                        .map_err(|e| sqlite_err(path, e))?;
                    return Ok(meta);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{editor_from_loaded, load_editor, transact_editor};
    use crate::test_support::FakeEnv;
    use vidcut_commands::Envelope;
    use vidcut_edit::editor::Editor;
    use vidcut_project::model::Settings;

    fn bin(name: &str) -> Envelope {
        Envelope::from_json(json!({"method": "bins.add", "params": {"path": name}})).unwrap()
    }

    fn apply_written(editor: &mut Editor, given: &mut usize, written: Vec<Written>) {
        for w in written {
            editor.saved(w.moves, &w.meta, w.added);
            *given -= w.moves;
        }
    }

    fn add(file: &mut LiveFile, editor: &mut Editor, given: &mut usize, name: &str) {
        let edited = file.edit(|written, newer| {
            apply_written(editor, given, written);
            if let Some(loaded) = newer {
                *editor = editor_from_loaded(loaded);
                *given = 0;
            }
            let was = editor.unsaved();
            let res = editor.apply(bin(name), &FakeEnv::default().settings(), None, 0, |_| {
                Ok(())
            });
            let pending = (editor.unsaved() != was).then(|| {
                let moves = editor.moved()[*given..].to_vec();
                *given = editor.moved().len();
                PendingSave {
                    project: editor.project().clone(),
                    moves,
                    generation: editor.db_generation(),
                }
            });
            (res, pending)
        });
        edited.unwrap().result.unwrap();
        file.until_saved().wait();
    }

    fn with_an_edit_the_disk_refused(dir: &Path) -> (LiveFile, Editor, usize) {
        let path = dir.join("p.vidcut");
        Store::create(&path, &Project::new(Settings::default())).unwrap();
        let (mut file, loaded) =
            LiveFile::open(&path, vidcut_edit::validate::check_loaded, || ()).unwrap();
        let mut editor = editor_from_loaded(loaded);
        let mut given = 0;
        let full = "CREATE TEMP TRIGGER full BEFORE INSERT ON meta \
                    BEGIN SELECT RAISE(ABORT, 'disk full'); END;";
        let run = |sql| file.store.conn().as_ref().unwrap().execute_batch(sql);
        run(full).unwrap();
        add(&mut file, &mut editor, &mut given, "a");
        let run = |sql| file.store.conn().as_ref().unwrap().execute_batch(sql);
        run("DROP TRIGGER full").unwrap();
        let (written, saved) = file.saved();
        apply_written(&mut editor, &mut given, written);
        assert!(saved[0].result.is_err());
        (file, editor, given)
    }

    #[test]
    fn the_next_edit_saves_an_edit_the_disk_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (mut file, mut editor, mut given) = with_an_edit_the_disk_refused(dir.path());
        add(&mut file, &mut editor, &mut given, "b");
        let loaded = load_editor(&file.store).unwrap();
        assert_eq!(
            (loaded.project().bins.clone(), loaded.history_counts()),
            (vec!["a".to_string(), "b".into()], (2, 0))
        );
    }

    #[test]
    fn closing_keeps_what_another_program_saved_after_a_failed_save() {
        let dir = tempfile::tempdir().unwrap();
        let (mut file, mut editor, mut given) = with_an_edit_the_disk_refused(dir.path());
        let other = Store::open(file.store.path()).unwrap();
        transact_editor(&other, |ed| {
            ed.apply(
                bin("b"),
                &FakeEnv::default().settings(),
                None,
                0,
                |_| Ok(()),
            )
        })
        .unwrap();
        let (written, _) = file.close(|| {
            let moves = editor.moved()[given..].to_vec();
            given = editor.moved().len();
            PendingSave {
                project: editor.project().clone(),
                moves,
                generation: editor.db_generation(),
            }
        });
        apply_written(&mut editor, &mut given, written);
        editor.close_db();
        assert_eq!(load_editor(&other).unwrap().project().bins, ["b"]);
    }
}
