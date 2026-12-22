use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_project::encoders::Availability;
use vidcut_project::model::PluginFormat;
use vidcut_project::plugins::{FailedPlugin, PluginCatalog, PluginInfo, ScannedFile};
use vidcut_project::render_cache::MadeRecord;

pub(crate) const FILE_NAME: &str = "cache.db";
const APP_ID: i32 = 0x5643_4344;
const SCHEMA_VERSION: i32 = 2;

const SCHEMA: &str = "\
PRAGMA application_id = 1447248708;
PRAGMA user_version = 2;
CREATE TABLE encoder_tests (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    key TEXT NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE encoder_probing (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    pid INTEGER NOT NULL
);
CREATE TABLE decoder_tests (
    key TEXT PRIMARY KEY,
    tested_prefix TEXT NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE plugin_scanned (
    format INTEGER NOT NULL,
    path TEXT NOT NULL,
    ord INTEGER NOT NULL,
    mtime_secs INTEGER NOT NULL,
    size INTEGER NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (format, path)
);
CREATE TABLE plugin_extra (
    format INTEGER NOT NULL,
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (format, id)
);
CREATE TABLE plugin_failed (
    format INTEGER NOT NULL,
    path TEXT NOT NULL,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    error TEXT NOT NULL,
    mtime_secs INTEGER NOT NULL,
    size INTEGER NOT NULL,
    PRIMARY KEY (format, path)
);
CREATE TABLE speech_replies (
    key TEXT PRIMARY KEY,
    bytes BLOB NOT NULL
);
CREATE TABLE render_cache_videos (
    name TEXT PRIMARY KEY,
    keys BLOB NOT NULL,
    made BLOB
);
CREATE TABLE render_cache_drops (
    dir TEXT NOT NULL,
    mark BLOB NOT NULL,
    PRIMARY KEY (dir, mark)
);
";

pub type RenderCacheEntries = (Vec<(String, Vec<[u8; 16]>)>, Vec<[u8; 16]>);

#[derive(Serialize, Deserialize)]
pub struct DecoderEntry {
    pub found: Option<Vec<(String, String)>>,
    pub codecs: Vec<String>,
}

pub fn path() -> PathBuf {
    path_in(&vidcut_system::dirs::cache())
}

pub(crate) fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

fn db_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

fn mp_enc<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(v).map_err(|e| Error::internal(e.to_string()))
}

fn mp_dec<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|e| Error::invalid(format!("{}: {e}", path.display())))
}

fn format_code(format: PluginFormat) -> i64 {
    match format {
        PluginFormat::Vst3 => 0,
        PluginFormat::Au => 1,
        PluginFormat::Clap => 2,
    }
}

fn format_from_code(code: i64) -> Option<PluginFormat> {
    match code {
        0 => Some(PluginFormat::Vst3),
        1 => Some(PluginFormat::Au),
        2 => Some(PluginFormat::Clap),
        _ => None,
    }
}

fn is_corrupt(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let target = if suffix.is_empty() {
            path.to_path_buf()
        } else {
            let mut s = path.as_os_str().to_os_string();
            s.push(suffix);
            PathBuf::from(s)
        };
        let _ = std::fs::remove_file(target);
    }
}

fn configure_conn(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    conn.busy_timeout(crate::store::BUSY_TIMEOUT)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let remote = vidcut_system::dirs::on_network(path);
    let want = if remote { "delete" } else { "wal" };
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case(want) {
        let pragma = if remote {
            "PRAGMA journal_mode = DELETE;"
        } else {
            "PRAGMA journal_mode = WAL;"
        };
        conn.execute_batch(pragma)?;
    }
    conn.execute_batch("PRAGMA synchronous = NORMAL;")
}

enum Header {
    Empty,
    Ready,
    Bad,
}

fn check_header(conn: &Connection) -> rusqlite::Result<Header> {
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let app_id: i32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if version == 0 {
        let objects: i64 =
            conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))?;
        return Ok(if app_id == 0 && objects == 0 {
            Header::Empty
        } else {
            Header::Bad
        });
    }
    if app_id == APP_ID && version == SCHEMA_VERSION {
        Ok(Header::Ready)
    } else {
        Ok(Header::Bad)
    }
}

fn is_missing(e: &rusqlite::Error) -> bool {
    e.sqlite_error_code() == Some(ErrorCode::CannotOpen)
}

fn init_fresh(dir: &Path) -> Result<CacheDb> {
    std::fs::create_dir_all(dir).map_err(|e| db_err(dir, e))?;
    let path = path_in(dir);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(&path, flags).map_err(|e| db_err(&path, e))?;
    configure_conn(&conn, &path).map_err(|e| db_err(&path, e))?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| db_err(&path, e))?;
    match check_header(&tx).map_err(|e| db_err(&path, e))? {
        Header::Empty => {
            tx.execute_batch(SCHEMA).map_err(|e| db_err(&path, e))?;
        }
        Header::Ready => {}
        Header::Bad => {
            return Err(Error::invalid(format!(
                "{} is not a supported vidcut cache database",
                path.display()
            )));
        }
    }
    tx.commit().map_err(|e| db_err(&path, e))?;
    Ok(CacheDb { conn, path })
}

fn heal_and_init(dir: &Path) -> Result<CacheDb> {
    std::fs::create_dir_all(dir).map_err(|e| db_err(dir, e))?;
    let path = path_in(dir);
    let _lock = vidcut_system::temp::lock(&path).map_err(|e| db_err(&path, e))?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let need_unlink = match Connection::open_with_flags(&path, flags) {
        Ok(mut conn) => match configure_conn(&conn, &path).and_then(|()| check_header(&conn)) {
            Ok(Header::Ready) => return Ok(CacheDb { conn, path }),
            Ok(Header::Empty) => {
                let res = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .and_then(|tx| {
                        let hdr = check_header(&tx)?;
                        match hdr {
                            Header::Empty => {
                                tx.execute_batch(SCHEMA)?;
                                tx.commit()?;
                                Ok(Header::Ready)
                            }
                            other => Ok(other),
                        }
                    });
                match res {
                    Ok(Header::Ready) => return Ok(CacheDb { conn, path }),
                    Ok(Header::Empty | Header::Bad) => true,
                    Err(e) if is_corrupt(&e) => true,
                    Err(e) => return Err(db_err(&path, e)),
                }
            }
            Ok(Header::Bad) => true,
            Err(e) if is_corrupt(&e) => true,
            Err(e) => return Err(db_err(&path, e)),
        },
        Err(e) if is_corrupt(&e) => true,
        Err(e) => return Err(db_err(&path, e)),
    };
    if need_unlink {
        remove_db_files(&path);
    }
    init_fresh(dir)
}

pub struct CacheDb {
    conn: Connection,
    path: PathBuf,
}

impl CacheDb {
    pub fn open() -> Result<Self> {
        Self::open_in(&vidcut_system::dirs::cache())
    }

    pub(crate) fn open_in(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(|e| db_err(dir, e))?;
        let path = path_in(dir);
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = match Connection::open_with_flags(&path, flags) {
            Ok(conn) => conn,
            Err(e) if is_corrupt(&e) => return heal_and_init(dir),
            Err(e) => return Err(db_err(&path, e)),
        };
        match configure_conn(&conn, &path).and_then(|()| check_header(&conn)) {
            Ok(Header::Ready) => Ok(Self { conn, path }),
            Ok(Header::Empty) => {
                let res = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .and_then(|tx| match check_header(&tx)? {
                        Header::Empty => {
                            tx.execute_batch(SCHEMA)?;
                            tx.commit()?;
                            Ok(Header::Ready)
                        }
                        other => Ok(other),
                    });
                match res {
                    Ok(Header::Ready) => Ok(Self { conn, path }),
                    Ok(Header::Empty | Header::Bad) => {
                        drop(conn);
                        heal_and_init(dir)
                    }
                    Err(e) if is_corrupt(&e) => {
                        drop(conn);
                        heal_and_init(dir)
                    }
                    Err(e) => Err(db_err(&path, e)),
                }
            }
            Ok(Header::Bad) => {
                drop(conn);
                heal_and_init(dir)
            }
            Err(e) if is_corrupt(&e) => {
                drop(conn);
                heal_and_init(dir)
            }
            Err(e) => Err(db_err(&path, e)),
        }
    }

    fn open_readonly(dir: &Path) -> Result<Option<Self>> {
        let path = path_in(dir);
        if !path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = match Connection::open_with_flags(&path, flags) {
            Ok(conn) => conn,
            Err(e) if is_corrupt(&e) || is_missing(&e) || !path.exists() => return Ok(None),
            Err(e) => return Err(db_err(&path, e)),
        };
        match conn
            .busy_timeout(crate::store::BUSY_TIMEOUT)
            .and_then(|()| check_header(&conn))
        {
            Ok(Header::Ready) => Ok(Some(Self { conn, path })),
            Ok(Header::Empty | Header::Bad) => Ok(None),
            Err(e) if is_corrupt(&e) || is_missing(&e) => Ok(None),
            Err(e) => Err(db_err(&path, e)),
        }
    }

    fn open_existing(dir: &Path) -> Result<Option<Self>> {
        let path = path_in(dir);
        if !path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = match Connection::open_with_flags(&path, flags) {
            Ok(conn) => conn,
            Err(e) if is_corrupt(&e) || is_missing(&e) || !path.exists() => return Ok(None),
            Err(e) => return Err(db_err(&path, e)),
        };
        match configure_conn(&conn, &path).and_then(|()| check_header(&conn)) {
            Ok(Header::Ready) => Ok(Some(Self { conn, path })),
            Ok(Header::Empty | Header::Bad) => Ok(None),
            Err(e) if is_corrupt(&e) || is_missing(&e) => Ok(None),
            Err(e) => Err(db_err(&path, e)),
        }
    }

    pub(crate) fn encoder_tests(&self) -> Result<Option<(String, Availability)>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key, body FROM encoder_tests WHERE id = 1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(row) => {
                let (key, bytes) = row.map_err(|e| db_err(&self.path, e))?;
                match mp_dec(&self.path, &bytes) {
                    Ok(avail) => Ok(Some((key, avail))),
                    Err(_) => Ok(None),
                }
            }
            None => Ok(None),
        }
    }

    pub(crate) fn save_encoder_tests(
        &mut self,
        key: &str,
        availability: &Availability,
    ) -> Result<()> {
        let body = mp_enc(availability)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO encoder_tests (id, key, body) VALUES (1, ?1, ?2)",
            params![key, body],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.execute("DELETE FROM encoder_probing", [])
            .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub(crate) fn encoder_probing(&self) -> Result<Option<u32>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT pid FROM encoder_probing WHERE id = 1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(row) => {
                let pid = row.map_err(|e| db_err(&self.path, e))?;
                Ok(u32::try_from(pid).ok())
            }
            None => Ok(None),
        }
    }

    pub(crate) fn set_encoder_probing(&mut self, pid: Option<u32>) -> Result<()> {
        let _ = self.conn.execute_batch("PRAGMA synchronous = FULL;");
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        match pid {
            Some(pid) => {
                tx.execute(
                    "INSERT OR REPLACE INTO encoder_probing (id, pid) VALUES (1, ?1)",
                    params![i64::from(pid)],
                )
                .map_err(|e| db_err(&self.path, e))?;
            }
            None => {
                tx.execute("DELETE FROM encoder_probing", [])
                    .map_err(|e| db_err(&self.path, e))?;
            }
        }
        let done = tx.commit().map_err(|e| db_err(&self.path, e));
        let _ = self.conn.execute_batch("PRAGMA synchronous = NORMAL;");
        done
    }

    pub fn load_encoder_tests() -> Option<(String, Availability)> {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("opening cache DB for encoder tests: {e}");
                return None;
            }
        };
        match db.encoder_tests() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("reading encoder tests: {e}");
                None
            }
        }
    }

    pub fn load_encoder_probing() -> Option<u32> {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("opening cache DB for encoder probe: {e}");
                return None;
            }
        };
        match db.encoder_probing() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("reading encoder probe: {e}");
                None
            }
        }
    }

    pub fn write_encoder_probing(pid: Option<u32>) -> Result<()> {
        Self::open()?.set_encoder_probing(pid)
    }

    pub fn write_encoder_tests(key: &str, availability: &Availability) -> Result<()> {
        Self::open()?.save_encoder_tests(key, availability)
    }

    pub(crate) fn decoder_test(&self, key: &str) -> Result<Option<DecoderEntry>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT body FROM decoder_tests WHERE key = ?1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map(params![key], |r| r.get::<_, Vec<u8>>(0))
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(row) => {
                let bytes = row.map_err(|e| db_err(&self.path, e))?;
                Ok(mp_dec(&self.path, &bytes).ok())
            }
            None => Ok(None),
        }
    }

    pub(crate) fn save_decoder_test(
        &mut self,
        tested_prefix: &str,
        key: &str,
        entry: &DecoderEntry,
    ) -> Result<()> {
        let body = mp_enc(entry)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "DELETE FROM decoder_tests WHERE tested_prefix != ?1",
            params![tested_prefix],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO decoder_tests (key, tested_prefix, body) VALUES (?1, ?2, ?3)",
            params![key, tested_prefix, body],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_decoder_test(key: &str) -> Option<DecoderEntry> {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("opening cache DB for decoder tests: {e}");
                return None;
            }
        };
        match db.decoder_test(key) {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("reading decoder tests: {e}");
                None
            }
        }
    }

    pub fn write_decoder_test(tested_prefix: &str, key: &str, entry: &DecoderEntry) -> Result<()> {
        Self::open()?.save_decoder_test(tested_prefix, key, entry)
    }

    fn read_plugins_tx(tx: &Transaction<'_>, path: &Path) -> Result<PluginCatalog> {
        let mut scanned = Vec::new();
        let mut plugins = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT format, path, mtime_secs, size, body FROM plugin_scanned ORDER BY ord ASC",
                )
                .map_err(|e| db_err(path, e))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Vec<u8>>(4)?,
                    ))
                })
                .map_err(|e| db_err(path, e))?;
            for row in rows {
                let (fmt, p, mtime, size, body) = row.map_err(|e| db_err(path, e))?;
                let Some(format) = format_from_code(fmt) else {
                    continue;
                };
                let found: Vec<PluginInfo> = mp_dec(path, &body)?;
                plugins.extend(found.iter().cloned());
                scanned.push(ScannedFile {
                    format,
                    path: PathBuf::from(p),
                    mtime_secs: mtime.max(0) as u64,
                    size: size.max(0) as u64,
                    plugins: found,
                });
            }
        }
        {
            let mut stmt = tx
                .prepare_cached("SELECT body FROM plugin_extra ORDER BY ord ASC")
                .map_err(|e| db_err(path, e))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, Vec<u8>>(0))
                .map_err(|e| db_err(path, e))?;
            for row in rows {
                let body = row.map_err(|e| db_err(path, e))?;
                let info: PluginInfo = mp_dec(path, &body)?;
                plugins.push(info);
            }
        }
        let mut failed = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT format, path, name, error, mtime_secs, size FROM plugin_failed ORDER BY ord ASC",
                )
                .map_err(|e| db_err(path, e))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                })
                .map_err(|e| db_err(path, e))?;
            for row in rows {
                let (fmt, p, name, error, mtime, size) = row.map_err(|e| db_err(path, e))?;
                let Some(format) = format_from_code(fmt) else {
                    continue;
                };
                failed.push(FailedPlugin {
                    format,
                    path: PathBuf::from(p),
                    name,
                    error,
                    mtime_secs: mtime.max(0) as u64,
                    size: size.max(0) as u64,
                });
            }
        }
        plugins.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.format.cmp(&b.format))
                .then_with(|| a.id.cmp(&b.id))
        });
        plugins.dedup_by(|a, b| a.format == b.format && a.id.eq_ignore_ascii_case(&b.id));
        Ok(PluginCatalog {
            scanned,
            plugins,
            failed,
        })
    }

    pub fn plugins(&self) -> Result<PluginCatalog> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let cat = Self::read_plugins_tx(&tx, &self.path)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(cat)
    }

    pub(crate) fn save_plugins(&mut self, cat: &PluginCatalog) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        for table in ["plugin_scanned", "plugin_extra", "plugin_failed"] {
            tx.execute(&format!("DELETE FROM {table}"), [])
                .map_err(|e| db_err(&self.path, e))?;
        }
        let mut from_scanned: BTreeSet<(PluginFormat, String)> = BTreeSet::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO plugin_scanned (format, path, ord, mtime_secs, size, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|e| db_err(&self.path, e))?;
            for (ord, s) in cat.scanned.iter().enumerate() {
                for p in &s.plugins {
                    from_scanned.insert((p.format, p.id.to_ascii_lowercase()));
                }
                let body = mp_enc(&s.plugins)?;
                stmt.execute(params![
                    format_code(s.format),
                    s.path.to_string_lossy().as_ref(),
                    ord as i64,
                    s.mtime_secs as i64,
                    s.size as i64,
                    body,
                ])
                .map_err(|e| db_err(&self.path, e))?;
            }
        }
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO plugin_extra (format, id, ord, body) VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(|e| db_err(&self.path, e))?;
            let mut ord = 0i64;
            for p in &cat.plugins {
                let key = (p.format, p.id.to_ascii_lowercase());
                if from_scanned.contains(&key) {
                    continue;
                }
                let body = mp_enc(p)?;
                stmt.execute(params![format_code(p.format), p.id, ord, body])
                    .map_err(|e| db_err(&self.path, e))?;
                ord += 1;
            }
        }
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO plugin_failed (format, path, ord, name, error, mtime_secs, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .map_err(|e| db_err(&self.path, e))?;
            for (ord, f) in cat.failed.iter().enumerate() {
                stmt.execute(params![
                    format_code(f.format),
                    f.path.to_string_lossy().as_ref(),
                    ord as i64,
                    f.name,
                    f.error,
                    f.mtime_secs as i64,
                    f.size as i64,
                ])
                .map_err(|e| db_err(&self.path, e))?;
            }
        }
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_plugins() -> Result<PluginCatalog> {
        match Self::open_readonly(&vidcut_system::dirs::cache())? {
            Some(db) => db.plugins(),
            None => Ok(PluginCatalog::default()),
        }
    }

    pub fn write_plugins(cat: &PluginCatalog) -> Result<()> {
        Self::open()?.save_plugins(cat)
    }

    pub(crate) fn speech_reply(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT bytes FROM speech_replies WHERE key = ?1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map(params![key], |r| r.get::<_, Vec<u8>>(0))
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(r) => r.map(Some).map_err(|e| db_err(&self.path, e)),
            None => Ok(None),
        }
    }

    pub(crate) fn save_speech_reply(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO speech_replies (key, bytes) VALUES (?1, ?2)",
            params![key, bytes],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_speech_reply(key: &str) -> Option<Vec<u8>> {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("opening cache DB for speech reply: {e}");
                return None;
            }
        };
        match db.speech_reply(key) {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("reading speech reply: {e}");
                None
            }
        }
    }

    pub fn write_speech_reply(key: &str, bytes: &[u8]) -> Result<()> {
        Self::open()?.save_speech_reply(key, bytes)
    }

    pub fn speech_replies_usage() -> (u64, u64) {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return (0, 0),
            Err(e) => {
                vidcut_log::warn!("opening cache DB for speech reply usage: {e}");
                return (0, 0);
            }
        };
        match db.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(bytes)), 0) FROM speech_replies",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        ) {
            Ok((c, b)) => (c.max(0) as u64, b.max(0) as u64),
            Err(e) => {
                vidcut_log::warn!("reading speech reply usage: {e}");
                (0, 0)
            }
        }
    }

    fn is_drop_resettable(drop_dir: &str, cache_dir: &Path, keep_dirs: &[PathBuf]) -> bool {
        let p = Path::new(drop_dir);
        p.starts_with(cache_dir) && !keep_dirs.iter().any(|k| p.starts_with(k))
    }

    pub(crate) fn has_kept_rows(dir: &Path, keep_downloads: bool, keep_dirs: &[PathBuf]) -> bool {
        if keep_downloads {
            return true;
        }
        let Ok(Some(db)) = Self::open_readonly(dir) else {
            return false;
        };
        let Ok(tx) = db.conn.unchecked_transaction() else {
            return false;
        };
        let has_videos = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM render_cache_videos LIMIT 1)",
                [],
                |r| r.get::<_, i64>(0),
            )
            .is_ok_and(|n| n != 0);
        if has_videos {
            return true;
        }
        let canon_cache = Self::dir_key(dir);
        let cache_path = Path::new(&canon_cache);
        let Ok(mut stmt) = tx.prepare_cached("SELECT DISTINCT dir FROM render_cache_drops") else {
            return false;
        };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
            return false;
        };
        rows.flatten()
            .any(|d| !Self::is_drop_resettable(&d, cache_path, keep_dirs))
    }

    pub(crate) fn reset_report(
        dir: &Path,
        keep_downloads: bool,
        keep_dirs: &[PathBuf],
    ) -> Result<Vec<String>> {
        let Some(db) = Self::open_readonly(dir)? else {
            return Ok(Vec::new());
        };
        let tx = db
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&db.path, e))?;
        let has = |table: &str| -> Result<bool> {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} LIMIT 1)");
            tx.query_row(&sql, [], |r| r.get::<_, i64>(0))
                .map(|n| n != 0)
                .map_err(|e| db_err(&db.path, e))
        };
        let mut removed = Vec::new();
        for table in [
            "encoder_tests",
            "encoder_probing",
            "decoder_tests",
            "plugin_scanned",
            "plugin_extra",
            "plugin_failed",
        ] {
            if has(table)? {
                removed.push(table.into());
            }
        }
        if !keep_downloads && has("speech_replies")? {
            removed.push("speech_replies".into());
        }
        let canon_cache = Self::dir_key(dir);
        let cache_path = Path::new(&canon_cache);
        let has_resettable_drops = {
            let mut stmt = tx
                .prepare_cached("SELECT DISTINCT dir FROM render_cache_drops")
                .map_err(|e| db_err(&db.path, e))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| db_err(&db.path, e))?;
            let mut hit = false;
            for row in rows {
                if Self::is_drop_resettable(
                    &row.map_err(|e| db_err(&db.path, e))?,
                    cache_path,
                    keep_dirs,
                ) {
                    hit = true;
                    break;
                }
            }
            hit
        };
        if has_resettable_drops {
            removed.push("render_cache_drops".into());
        }
        tx.commit().map_err(|e| db_err(&db.path, e))?;
        Ok(removed)
    }

    pub fn reset_keep(dir: &Path, keep_downloads: bool, keep_dirs: &[PathBuf]) -> Result<()> {
        let Some(mut db) = Self::open_existing(dir)? else {
            return Ok(());
        };
        let canon_cache = Self::dir_key(dir);
        let cache_path = Path::new(&canon_cache);
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        for table in [
            "encoder_tests",
            "encoder_probing",
            "decoder_tests",
            "plugin_scanned",
            "plugin_extra",
            "plugin_failed",
        ] {
            tx.execute(&format!("DELETE FROM {table}"), [])
                .map_err(|e| db_err(&db.path, e))?;
        }
        if !keep_downloads {
            tx.execute("DELETE FROM speech_replies", [])
                .map_err(|e| db_err(&db.path, e))?;
        }
        let drop_dirs: Vec<String> = {
            let mut stmt = tx
                .prepare_cached("SELECT DISTINCT dir FROM render_cache_drops")
                .map_err(|e| db_err(&db.path, e))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| db_err(&db.path, e))?;
            let mut dirs = Vec::new();
            for row in rows {
                let d = row.map_err(|e| db_err(&db.path, e))?;
                if Self::is_drop_resettable(&d, cache_path, keep_dirs) {
                    dirs.push(d);
                }
            }
            dirs
        };
        for d in drop_dirs {
            tx.execute("DELETE FROM render_cache_drops WHERE dir = ?1", params![d])
                .map_err(|e| db_err(&db.path, e))?;
        }
        tx.commit().map_err(|e| db_err(&db.path, e))?;
        let _ = db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    }

    fn dir_key(dir: &Path) -> String {
        use std::path::Component;
        let mut norm = PathBuf::new();
        for c in dir.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    if matches!(norm.components().next_back(), Some(Component::Normal(_))) {
                        norm.pop();
                    } else if !matches!(
                        norm.components().next_back(),
                        Some(Component::RootDir | Component::Prefix(_))
                    ) {
                        norm.push(c);
                    }
                }
                other => norm.push(other),
            }
        }
        let mut suffix = Vec::new();
        let mut cur = norm.as_path();
        let mut real = loop {
            if let Ok(canon) = vidcut_system::dirs::canonical(cur) {
                break canon;
            }
            match (cur.parent(), cur.file_name()) {
                (Some(parent), Some(name)) => {
                    suffix.push(name);
                    cur = parent;
                }
                _ => break cur.to_path_buf(),
            }
        };
        for name in suffix.into_iter().rev() {
            real.push(name);
        }
        real.to_string_lossy().into_owned()
    }

    fn decode_keys(bytes: &[u8]) -> Vec<[u8; 16]> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(16) {
            return Vec::new();
        }
        bytes.as_chunks::<16>().0.to_vec()
    }

    pub fn render_cache_entries(dir: &Path, names: &[String]) -> Result<RenderCacheEntries> {
        let Some(db) = Self::open_readonly(&vidcut_system::dirs::cache())? else {
            return Ok((Vec::new(), Vec::new()));
        };
        let key = Self::dir_key(dir);
        let tx = db
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&db.path, e))?;
        let mut videos = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached("SELECT keys FROM render_cache_videos WHERE name = ?1")
                .map_err(|e| db_err(&db.path, e))?;
            for name in names {
                let mut rows = stmt
                    .query_map(params![name], |r| r.get::<_, Vec<u8>>(0))
                    .map_err(|e| db_err(&db.path, e))?;
                if let Some(row) = rows.next() {
                    let raw = row.map_err(|e| db_err(&db.path, e))?;
                    videos.push((name.clone(), Self::decode_keys(&raw)));
                }
            }
        }
        let mut drops = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached("SELECT mark FROM render_cache_drops WHERE dir = ?1")
                .map_err(|e| db_err(&db.path, e))?;
            let rows = stmt
                .query_map(params![&key], |r| r.get::<_, Vec<u8>>(0))
                .map_err(|e| db_err(&db.path, e))?;
            for row in rows {
                let raw = row.map_err(|e| db_err(&db.path, e))?;
                if let Ok(mark) = <[u8; 16]>::try_from(raw.as_slice()) {
                    drops.push(mark);
                }
            }
        }
        tx.commit().map_err(|e| db_err(&db.path, e))?;
        Ok((videos, drops))
    }

    pub(crate) fn render_cache_put_video(
        name: &str,
        keys: &[[u8; 16]],
        made: &MadeRecord,
    ) -> Result<()> {
        let mut db = Self::open()?;
        let raw_keys: Vec<u8> = keys.iter().flatten().copied().collect();
        let made_blob = mp_enc(made)?;
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO render_cache_videos (name, keys, made) VALUES (?1, ?2, ?3)",
            params![name, raw_keys, made_blob],
        )
        .map_err(|e| db_err(&db.path, e))?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }

    pub fn render_cache_made(name: &str) -> Option<MadeRecord> {
        let db = match Self::open_readonly(&vidcut_system::dirs::cache()) {
            Ok(Some(db)) => db,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("opening cache DB for render cache metadata: {e}");
                return None;
            }
        };
        let mut stmt = match db
            .conn
            .prepare_cached("SELECT made FROM render_cache_videos WHERE name = ?1")
        {
            Ok(stmt) => stmt,
            Err(e) => {
                vidcut_log::warn!("preparing render cache metadata lookup: {e}");
                return None;
            }
        };
        let mut rows = match stmt.query_map(params![name], |r| r.get::<_, Option<Vec<u8>>>(0)) {
            Ok(rows) => rows,
            Err(e) => {
                vidcut_log::warn!("reading render cache metadata {name}: {e}");
                return None;
            }
        };
        let bytes = match rows.next()? {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return None,
            Err(e) => {
                vidcut_log::warn!("reading render cache metadata {name}: {e}");
                return None;
            }
        };
        match mp_dec(&db.path, &bytes) {
            Ok(record) => Some(record),
            Err(e) => {
                vidcut_log::warn!("decoding render cache metadata {name}: {e}");
                None
            }
        }
    }

    pub fn render_cache_remove_video(name: &str) -> Result<()> {
        let Some(mut db) = Self::open_existing(&vidcut_system::dirs::cache())? else {
            return Ok(());
        };
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute(
            "DELETE FROM render_cache_videos WHERE name = ?1",
            params![name],
        )
        .map_err(|e| db_err(&db.path, e))?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }

    pub fn render_cache_add_drop(dir: &Path, mark: [u8; 16]) -> Result<()> {
        let mut db = Self::open()?;
        let dir_key = Self::dir_key(dir);
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute(
            "INSERT OR IGNORE INTO render_cache_drops (dir, mark) VALUES (?1, ?2)",
            params![dir_key, mark.as_slice()],
        )
        .map_err(|e| db_err(&db.path, e))?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }

    pub fn render_cache_clear_dir(dir: &Path, names: &[String]) -> Result<()> {
        let Some(mut db) = Self::open_existing(&vidcut_system::dirs::cache())? else {
            return Ok(());
        };
        let dir_key = Self::dir_key(dir);
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        for name in names {
            tx.execute(
                "DELETE FROM render_cache_videos WHERE name = ?1",
                params![name],
            )
            .map_err(|e| db_err(&db.path, e))?;
        }
        tx.execute(
            "DELETE FROM render_cache_drops WHERE dir = ?1",
            params![&dir_key],
        )
        .map_err(|e| db_err(&db.path, e))?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }
}
