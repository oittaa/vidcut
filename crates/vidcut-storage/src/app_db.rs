use std::path::{Path, PathBuf};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_commands::ViewerBackground;
use vidcut_commands::registers::{Register, Slot, Slots, check_slot, empty_slots};
use vidcut_commands::window_state::{TimelineOptions, WindowState};
use vidcut_project::model::{
    Album, AlbumId, ClipId, Copied, Grab, PowerGrades, PowerGradesDelta, Still, StillId, TimelineId,
};
use vidcut_project::voices::{KnownVoice, Library as VoiceLibrary, VoiceSample};
use vidcut_settings::window::{MixerOptions, PoolOptions, SavedFolders, WindowPlacement};

pub const FILE_NAME: &str = "app.db";
const APP_ID: i32 = 0x5643_4150;
const SCHEMA_VERSION: i32 = 2;
const RECENT_LIMIT: usize = 10;

const WINDOW_STATE_SCHEMA: &str = "\
PRAGMA user_version = 2;
CREATE TABLE IF NOT EXISTS windows (
    name TEXT PRIMARY KEY,
    width REAL,
    height REAL,
    maximized INTEGER NOT NULL,
    win_left INTEGER,
    win_top INTEGER,
    win_right INTEGER,
    win_bottom INTEGER,
    macos TEXT,
    pos_x REAL,
    pos_y REAL
);
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    media TEXT,
    projects TEXT,
    exports TEXT
);
CREATE TABLE IF NOT EXISTS viewer_background (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    body BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS pool_options (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    metadata INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS mixer_options (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    vca INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS timeline_options (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    body BLOB NOT NULL
);
";

const SCHEMA: &str = "\
PRAGMA application_id = 1447248208;
PRAGMA user_version = 2;
CREATE TABLE registers (
    slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 1 AND 5),
    body BLOB NOT NULL
);
CREATE TABLE voices (
    id TEXT PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    color TEXT,
    model TEXT NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE powergrades_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    next_album INTEGER NOT NULL,
    next_still INTEGER NOT NULL,
    rev INTEGER NOT NULL
);
CREATE TABLE powergrade_albums (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL
);
CREATE TABLE powergrade_stills (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    album_id INTEGER NOT NULL REFERENCES powergrade_albums(id),
    label TEXT NOT NULL,
    picture TEXT NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE recent_projects (
    ord INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE
);
CREATE TABLE known_projects (
    ord INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE
);
INSERT INTO powergrades_meta (id, next_album, next_still, rev) VALUES (1, 2, 1, 0);
INSERT INTO powergrade_albums (id, ord, name) VALUES (1, 0, 'PowerGrade 1');
";

#[derive(Serialize, Deserialize)]
struct StillBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeline: Option<TimelineId>,
    track: usize,
    shot: usize,
    grab: Copied<Grab>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    imported: bool,
}

pub fn path() -> PathBuf {
    path_in(&vidcut_system::dirs::config())
}

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

pub fn powergrades_dir() -> PathBuf {
    vidcut_system::dirs::config().join("powergrades")
}

pub fn is_sidecar_of(path: &Path, db_path: &Path) -> bool {
    let Some(name) = db_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    path.parent() == db_path.parent()
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            n.strip_prefix(name)
                .is_some_and(|rest| matches!(rest, "-wal" | "-shm" | "-journal"))
        })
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

fn verify_header(conn: &Connection, path: &Path) -> Result<i32> {
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| db_err(path, e))?;
    let app_id: i32 = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|e| db_err(path, e))?;
    if version == 0 {
        let objects: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))
            .map_err(|e| db_err(path, e))?;
        if app_id == 0 && objects == 0 {
            return Ok(0);
        }
        return Err(Error::invalid(format!(
            "{} is not a supported vidcut app database (app_id={app_id}, version={version})",
            path.display()
        )));
    }
    if app_id != APP_ID || (version != 1 && version != SCHEMA_VERSION) {
        return Err(Error::invalid(format!(
            "{} is not a supported vidcut app database (app_id={app_id}, version={version})",
            path.display()
        )));
    }
    Ok(version)
}

fn ensure_schema(conn: &mut Connection, path: &Path) -> Result<()> {
    if verify_header(conn, path)? == SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| db_err(path, e))?;
    match verify_header(&tx, path)? {
        0 => {
            tx.execute_batch(SCHEMA).map_err(|e| db_err(path, e))?;
            tx.execute_batch(WINDOW_STATE_SCHEMA)
                .map_err(|e| db_err(path, e))?;
        }
        1 => tx
            .execute_batch(WINDOW_STATE_SCHEMA)
            .map_err(|e| db_err(path, e))?,
        _ => {}
    }
    tx.commit().map_err(|e| db_err(path, e))
}

pub struct AppDb {
    conn: Connection,
    path: PathBuf,
}

impl AppDb {
    pub fn open() -> Result<Self> {
        Self::open_in(&vidcut_system::dirs::config())
    }

    pub fn open_in(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(|e| db_err(dir, e))?;
        let path = path_in(dir);
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&path, flags).map_err(|e| db_err(&path, e))?;
        configure_conn(&conn, &path).map_err(|e| db_err(&path, e))?;
        ensure_schema(&mut conn, &path)?;
        Ok(Self { conn, path })
    }

    fn open_readonly(dir: &Path) -> Result<Option<Self>> {
        let path = path_in(dir);
        if !path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&path, flags).map_err(|e| db_err(&path, e))?;
        conn.busy_timeout(crate::store::BUSY_TIMEOUT)
            .map_err(|e| db_err(&path, e))?;
        if verify_header(&conn, &path)? == 0 {
            return Ok(None);
        }
        Ok(Some(Self { conn, path }))
    }

    fn is_v2(&self) -> Result<bool> {
        let version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| db_err(&self.path, e))?;
        Ok(version >= SCHEMA_VERSION)
    }

    fn open_existing(dir: &Path) -> Result<Option<Self>> {
        let path = path_in(dir);
        if !path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&path, flags).map_err(|e| db_err(&path, e))?;
        configure_conn(&conn, &path).map_err(|e| db_err(&path, e))?;
        match verify_header(&conn, &path)? {
            0 => return Ok(None),
            1 => ensure_schema(&mut conn, &path)?,
            _ => {}
        }
        Ok(Some(Self { conn, path }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_registers_tx(tx: &Transaction<'_>, path: &Path) -> Result<Slots> {
        let mut slots = empty_slots();
        let mut stmt = tx
            .prepare_cached("SELECT slot, body FROM registers ORDER BY slot ASC")
            .map_err(|e| db_err(path, e))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map_err(|e| db_err(path, e))?;
        for row in rows {
            let (slot, body) = row.map_err(|e| db_err(path, e))?;
            if let Ok(slot_u8) = u8::try_from(slot)
                && let Ok(idx) = check_slot(slot_u8)
            {
                slots[idx] = match rmp_serde::from_slice(&body) {
                    Ok(reg) => Slot::Filled(reg),
                    Err(e) => Slot::Unreadable(e.to_string()),
                };
            }
        }
        Ok(slots)
    }

    pub fn registers(&self) -> Result<Slots> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let slots = Self::read_registers_tx(&tx, &self.path)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(slots)
    }

    pub fn set_register(&mut self, slot: u8, reg: Option<&Register>) -> Result<Slots> {
        check_slot(slot)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        match reg {
            Some(r) => {
                let body = mp_enc(r)?;
                tx.execute(
                    "INSERT OR REPLACE INTO registers (slot, body) VALUES (?1, ?2)",
                    params![i64::from(slot), body],
                )
                .map_err(|e| db_err(&self.path, e))?;
            }
            None => {
                tx.execute(
                    "DELETE FROM registers WHERE slot = ?1",
                    params![i64::from(slot)],
                )
                .map_err(|e| db_err(&self.path, e))?;
            }
        }
        let slots = Self::read_registers_tx(&tx, &self.path)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(slots)
    }

    pub fn registers_in(dir: &Path) -> Result<Slots> {
        match Self::open_readonly(dir)? {
            Some(db) => db.registers(),
            None => Ok(empty_slots()),
        }
    }

    pub fn set_register_in(dir: &Path, slot: u8, reg: Option<&Register>) -> Result<Slots> {
        check_slot(slot)?;
        Self::open_in(dir)?.set_register(slot, reg)
    }

    fn read_voices_tx(tx: &Transaction<'_>, path: &Path) -> Result<VoiceLibrary> {
        let mut stmt = tx
            .prepare_cached("SELECT id, name, color, model, body FROM voices ORDER BY ord ASC")
            .map_err(|e| db_err(path, e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                ))
            })
            .map_err(|e| db_err(path, e))?;
        let mut voices = Vec::new();
        for row in rows {
            let (id, name, color, model, body) = row.map_err(|e| db_err(path, e))?;
            let samples: Vec<VoiceSample> = mp_dec(path, &body)?;
            voices.push(KnownVoice {
                id,
                name,
                color,
                model,
                samples,
            });
        }
        Ok(VoiceLibrary { voices })
    }

    fn write_voices_tx(tx: &Transaction<'_>, path: &Path, lib: &VoiceLibrary) -> Result<()> {
        tx.execute("DELETE FROM voices", [])
            .map_err(|e| db_err(path, e))?;
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO voices (id, ord, name, color, model, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| db_err(path, e))?;
        for (ord, v) in lib.voices.iter().enumerate() {
            let body = mp_enc(&v.samples)?;
            stmt.execute(params![v.id, ord as i64, v.name, v.color, v.model, body])
                .map_err(|e| db_err(path, e))?;
        }
        Ok(())
    }

    pub fn voices(&self) -> Result<VoiceLibrary> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let lib = Self::read_voices_tx(&tx, &self.path)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(lib)
    }

    pub fn voices_change<T>(
        &mut self,
        dry_run: bool,
        edit: impl FnOnce(&mut VoiceLibrary) -> Result<T>,
    ) -> Result<T> {
        if dry_run {
            return edit(&mut self.voices()?);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        let mut lib = Self::read_voices_tx(&tx, &self.path)?;
        let done = edit(&mut lib)?;
        Self::write_voices_tx(&tx, &self.path, &lib)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(done)
    }

    pub fn load_voices() -> Result<VoiceLibrary> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => db.voices(),
            None => Ok(VoiceLibrary::default()),
        }
    }

    pub fn change_voices<T>(
        dry_run: bool,
        edit: impl FnOnce(&mut VoiceLibrary) -> Result<T>,
    ) -> Result<T> {
        if dry_run {
            return edit(&mut Self::load_voices()?);
        }
        Self::open()?.voices_change(false, edit)
    }

    fn read_powergrades_tx(tx: &Transaction<'_>, path: &Path) -> Result<(PowerGrades, u64)> {
        let (next_album, next_still, rev): (i64, i64, i64) = tx
            .query_row(
                "SELECT next_album, next_still, rev FROM powergrades_meta WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| db_err(path, e))?;
        let mut albums = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached("SELECT id, name FROM powergrade_albums ORDER BY ord ASC")
                .map_err(|e| db_err(path, e))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| db_err(path, e))?;
            for row in rows {
                let (id, name) = row.map_err(|e| db_err(path, e))?;
                albums.push(Album {
                    id: AlbumId::powergrade_id(id.max(0) as u64),
                    name,
                });
            }
        }
        let mut stills = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT id, album_id, label, picture, body FROM powergrade_stills ORDER BY ord ASC",
                )
                .map_err(|e| db_err(path, e))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Vec<u8>>(4)?,
                    ))
                })
                .map_err(|e| db_err(path, e))?;
            for row in rows {
                let (id, album_id, label, picture, body_bytes) =
                    row.map_err(|e| db_err(path, e))?;
                let body: StillBody = mp_dec(path, &body_bytes)?;
                stills.push(Still {
                    id: StillId::powergrade_id(id.max(0) as u64),
                    album: AlbumId::powergrade_id(album_id.max(0) as u64),
                    clip: body.clip,
                    timeline: body.timeline,
                    track: body.track,
                    shot: body.shot,
                    grab: body.grab,
                    label,
                    picture,
                    imported: body.imported,
                });
            }
        }
        let pg = if albums.is_empty() {
            PowerGrades::default()
        } else {
            PowerGrades {
                albums,
                stills,
                next_album: next_album.max(1) as u64,
                next_still: next_still.max(1) as u64,
            }
        };
        Ok((pg, rev.max(0) as u64))
    }

    fn write_powergrades_tx(tx: &Transaction<'_>, path: &Path, pg: &PowerGrades) -> Result<()> {
        tx.execute("DELETE FROM powergrade_stills", [])
            .map_err(|e| db_err(path, e))?;
        tx.execute("DELETE FROM powergrade_albums", [])
            .map_err(|e| db_err(path, e))?;
        {
            let mut stmt = tx
                .prepare_cached("INSERT INTO powergrade_albums (id, ord, name) VALUES (?1, ?2, ?3)")
                .map_err(|e| db_err(path, e))?;
            for (ord, album) in pg.albums.iter().enumerate() {
                let id = album
                    .id
                    .powergrade()
                    .ok_or_else(|| Error::invalid(format!("non-PowerGrade album {}", album.id)))?;
                stmt.execute(params![id as i64, ord as i64, album.name])
                    .map_err(|e| db_err(path, e))?;
            }
        }
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO powergrade_stills (id, ord, album_id, label, picture, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|e| db_err(path, e))?;
            for (ord, still) in pg.stills.iter().enumerate() {
                let id = still
                    .id
                    .powergrade()
                    .ok_or_else(|| Error::invalid(format!("non-PowerGrade still {}", still.id)))?;
                let album_id = still.album.powergrade().ok_or_else(|| {
                    Error::invalid(format!("non-PowerGrade album {}", still.album))
                })?;
                let body = mp_enc(&StillBody {
                    clip: still.clip,
                    timeline: still.timeline,
                    track: still.track,
                    shot: still.shot,
                    grab: still.grab.clone(),
                    imported: still.imported,
                })?;
                stmt.execute(params![
                    id as i64,
                    ord as i64,
                    album_id as i64,
                    still.label,
                    still.picture,
                    body,
                ])
                .map_err(|e| db_err(path, e))?;
            }
        }
        tx.execute(
            "UPDATE powergrades_meta SET next_album = ?1, next_still = ?2, rev = rev + 1 WHERE id = 1",
            params![pg.next_album as i64, pg.next_still as i64],
        )
        .map_err(|e| db_err(path, e))?;
        Ok(())
    }

    pub fn powergrades_with_rev(&self) -> Result<(PowerGrades, u64)> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let res = Self::read_powergrades_tx(&tx, &self.path)?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(res)
    }

    pub fn powergrades(&self) -> Result<PowerGrades> {
        Ok(self.powergrades_with_rev()?.0)
    }

    pub fn save_powergrades(&mut self, pg: &PowerGrades) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        Self::write_powergrades_tx(&tx, &self.path, pg)?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn apply_powergrades_deltas_in(
        dir: &Path,
        deltas: &[(PowerGradesDelta, bool)],
    ) -> Result<()> {
        if deltas.is_empty() {
            return Ok(());
        }
        let mut db = Self::open_in(dir)?;
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        let (mut now, _) = Self::read_powergrades_tx(&tx, &db.path)?;
        for (delta, forward) in deltas {
            delta.apply(&mut now, *forward);
        }
        Self::write_powergrades_tx(&tx, &db.path, &now)?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }

    pub fn apply_powergrades_deltas(deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
        Self::apply_powergrades_deltas_in(&vidcut_system::dirs::config(), deltas)
    }

    pub fn apply_powergrades_if_matches_in(
        dir: &Path,
        delta: &PowerGradesDelta,
        expected: Option<&PowerGrades>,
        dry_run: bool,
    ) -> Result<()> {
        if dry_run {
            let orig = Self::load_powergrades_in(dir)?;
            if expected.is_some_and(|e| orig != *e) {
                return Err(Error::conflict(
                    "the PowerGrades changed while computing the edit; run it again",
                ));
            }
            return Ok(());
        }
        let mut db = Self::open_in(dir)?;
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        let (mut now, _) = Self::read_powergrades_tx(&tx, &db.path)?;
        if expected.is_some_and(|e| now != *e) {
            return Err(Error::conflict(
                "the PowerGrades changed while computing the edit; run it again",
            ));
        }
        delta.apply(&mut now, true);
        Self::write_powergrades_tx(&tx, &db.path, &now)?;
        tx.commit().map_err(|e| db_err(&db.path, e))
    }

    pub fn apply_powergrades_if_matches(
        delta: &PowerGradesDelta,
        expected: Option<&PowerGrades>,
        dry_run: bool,
    ) -> Result<()> {
        Self::apply_powergrades_if_matches_in(
            &vidcut_system::dirs::config(),
            delta,
            expected,
            dry_run,
        )
    }

    pub fn load_powergrades_in(dir: &Path) -> Result<PowerGrades> {
        Ok(Self::load_powergrades_with_rev_in(dir)?.0)
    }

    pub fn load_powergrades_with_rev_in(dir: &Path) -> Result<(PowerGrades, u64)> {
        match Self::open_readonly(dir)? {
            Some(db) => db.powergrades_with_rev(),
            None => Ok((PowerGrades::default(), 0)),
        }
    }

    pub fn load_powergrades() -> Result<PowerGrades> {
        Self::load_powergrades_in(&vidcut_system::dirs::config())
    }

    pub fn load_powergrades_with_rev() -> Result<(PowerGrades, u64)> {
        Self::load_powergrades_with_rev_in(&vidcut_system::dirs::config())
    }

    pub fn powergrades_rev_in(dir: &Path) -> Result<u64> {
        let Some(db) = Self::open_readonly(dir)? else {
            return Ok(0);
        };
        let rev: i64 = db
            .conn
            .query_row("SELECT rev FROM powergrades_meta WHERE id = 1", [], |r| {
                r.get(0)
            })
            .map_err(|e| db_err(&db.path, e))?;
        Ok(rev.max(0) as u64)
    }

    pub fn powergrades_rev() -> Result<u64> {
        Self::powergrades_rev_in(&vidcut_system::dirs::config())
    }

    fn read_paths_tx(tx: &Transaction<'_>, path: &Path, table: &str) -> Result<Vec<PathBuf>> {
        let sql = format!("SELECT path FROM {table} ORDER BY ord ASC");
        let mut stmt = tx.prepare_cached(&sql).map_err(|e| db_err(path, e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| db_err(path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(PathBuf::from(row.map_err(|e| db_err(path, e))?));
        }
        Ok(out)
    }

    pub fn recent_projects(&self) -> Result<Vec<PathBuf>> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let out = Self::read_paths_tx(&tx, &self.path, "recent_projects")?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(out)
    }

    pub fn add_recent_project(&mut self, project: &Path) -> Result<()> {
        let text = project.to_string_lossy().into_owned();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        let mut recent = Self::read_paths_tx(&tx, &self.path, "recent_projects")?;
        let canonical = PathBuf::from(&text);
        recent.retain(|p| p != &canonical);
        recent.insert(0, canonical);
        recent.truncate(RECENT_LIMIT);
        tx.execute("DELETE FROM recent_projects", [])
            .map_err(|e| db_err(&self.path, e))?;
        {
            let mut stmt = tx
                .prepare_cached("INSERT INTO recent_projects (ord, path) VALUES (?1, ?2)")
                .map_err(|e| db_err(&self.path, e))?;
            for (ord, p) in recent.iter().enumerate() {
                stmt.execute(params![ord as i64, p.to_string_lossy().as_ref()])
                    .map_err(|e| db_err(&self.path, e))?;
            }
        }
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_recent_projects_in(dir: &Path) -> Result<Vec<PathBuf>> {
        match Self::open_readonly(dir)? {
            Some(db) => db.recent_projects(),
            None => Ok(Vec::new()),
        }
    }

    pub fn load_recent_projects() -> Result<Vec<PathBuf>> {
        Self::load_recent_projects_in(&vidcut_system::dirs::config())
    }

    pub fn remember_recent_project(project: &Path) -> Result<()> {
        Self::remember_recent_project_in(&vidcut_system::dirs::config(), project)
    }

    pub fn remember_recent_project_in(dir: &Path, project: &Path) -> Result<()> {
        Self::open_in(dir)?.add_recent_project(project)
    }

    pub fn known_projects(&self) -> Result<Vec<PathBuf>> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&self.path, e))?;
        let out = Self::read_paths_tx(&tx, &self.path, "known_projects")?;
        tx.commit().map_err(|e| db_err(&self.path, e))?;
        Ok(out)
    }

    pub fn add_known_project(&mut self, project: &Path) -> Result<()> {
        let text = project.to_string_lossy().into_owned();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR IGNORE INTO known_projects (path) VALUES (?1)",
            params![text],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_known_projects_in(dir: &Path) -> Result<Vec<PathBuf>> {
        match Self::open_readonly(dir)? {
            Some(db) => db.known_projects(),
            None => Ok(Vec::new()),
        }
    }

    pub fn load_known_projects() -> Result<Vec<PathBuf>> {
        Self::load_known_projects_in(&vidcut_system::dirs::config())
    }

    pub fn remember_known_project(project: &Path) -> Result<()> {
        Self::remember_known_project_in(&vidcut_system::dirs::config(), project)
    }

    pub fn remember_known_project_in(dir: &Path, project: &Path) -> Result<()> {
        Self::open_in(dir)?.add_known_project(project)
    }

    pub fn reset_report(dir: &Path) -> Result<Vec<String>> {
        let Some(db) = Self::open_readonly(dir)? else {
            return Ok(Vec::new());
        };
        let tx = db
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(&db.path, e))?;
        let mut removed = Vec::new();
        let count = |sql: &str| -> Result<i64> {
            tx.query_row(sql, [], |r| r.get::<_, i64>(0))
                .map_err(|e| db_err(&db.path, e))
        };
        let pg_stills = count("SELECT COUNT(*) FROM powergrade_stills")?;
        let pg_albums = count("SELECT COUNT(*) FROM powergrade_albums")?;
        let default_album = pg_albums == 1
            && tx
                .query_row(
                    "SELECT id = 1 AND ord = 0 AND name = 'PowerGrade 1' FROM powergrade_albums LIMIT 1",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(|e| db_err(&db.path, e))?;
        let meta = tx
            .query_row(
                "SELECT next_album, next_still FROM powergrades_meta WHERE id = 1",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(|e| db_err(&db.path, e))?;
        if pg_stills > 0 || !default_album || meta != Some((2, 1)) {
            removed.push("powergrades".into());
        }
        let has = |table: &str| -> Result<bool> {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} LIMIT 1)");
            tx.query_row(&sql, [], |r| r.get::<_, i64>(0))
                .map(|n| n != 0)
                .map_err(|e| db_err(&db.path, e))
        };
        if has("recent_projects")? {
            removed.push("recent_projects".into());
        }
        if has("known_projects")? {
            removed.push("known_projects".into());
        }
        let is_v2 = db.is_v2()?;
        if is_v2 {
            for table in [
                "windows",
                "folders",
                "viewer_background",
                "pool_options",
                "mixer_options",
                "timeline_options",
            ] {
                if has(table)? {
                    removed.push(table.into());
                }
            }
        }
        tx.commit().map_err(|e| db_err(&db.path, e))?;
        Ok(removed)
    }

    pub fn reset_keep_user_data(dir: &Path) -> Result<()> {
        let Some(mut db) = Self::open_existing(dir)? else {
            return Ok(());
        };
        let tx = db
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute("DELETE FROM powergrade_stills", [])
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute("DELETE FROM powergrade_albums", [])
            .map_err(|e| db_err(&db.path, e))?;
        tx.execute(
            "INSERT INTO powergrade_albums (id, ord, name) VALUES (1, 0, 'PowerGrade 1')",
            [],
        )
        .map_err(|e| db_err(&db.path, e))?;
        tx.execute(
            "UPDATE powergrades_meta SET next_album = 2, next_still = 1, rev = rev + 1 WHERE id = 1",
            [],
        )
        .map_err(|e| db_err(&db.path, e))?;
        for table in [
            "recent_projects",
            "known_projects",
            "windows",
            "folders",
            "viewer_background",
            "pool_options",
            "mixer_options",
            "timeline_options",
        ] {
            tx.execute(&format!("DELETE FROM {table}"), [])
                .map_err(|e| db_err(&db.path, e))?;
        }
        tx.commit().map_err(|e| db_err(&db.path, e))?;
        let _ = db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    }

    pub fn window_placement(&self, name: &str) -> Result<Option<WindowPlacement>> {
        if !self.is_v2()? {
            return Ok(None);
        }
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT width, height, maximized, win_left, win_top, win_right, win_bottom, macos, pos_x, pos_y FROM windows WHERE name = ?1",
            )
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map(params![name], |r| {
                let size = match (r.get::<_, Option<f64>>(0)?, r.get::<_, Option<f64>>(1)?) {
                    (Some(w), Some(h)) => Some(Some([w as f32, h as f32])),
                    (None, None) => Some(None),
                    _ => None,
                };
                let windows = match (
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                ) {
                    (Some(l), Some(t), Some(rt), Some(b)) => match (
                        i32::try_from(l),
                        i32::try_from(t),
                        i32::try_from(rt),
                        i32::try_from(b),
                    ) {
                        (Ok(l), Ok(t), Ok(rt), Ok(b)) => Some(Some([l, t, rt, b])),
                        _ => None,
                    },
                    (None, None, None, None) => Some(None),
                    _ => None,
                };
                let position = match (r.get::<_, Option<f64>>(8)?, r.get::<_, Option<f64>>(9)?) {
                    (Some(x), Some(y)) => Some(Some([x as f32, y as f32])),
                    (None, None) => Some(None),
                    _ => None,
                };
                Ok((size, r.get::<_, i64>(2)? != 0, windows, r.get(7)?, position))
            })
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(row) => {
                let (Some(size), maximized, Some(windows), macos, Some(position)) =
                    row.map_err(|e| db_err(&self.path, e))?
                else {
                    return Ok(None);
                };
                let size_ok = size.is_none_or(|s| {
                    s.iter()
                        .all(|v| v.is_finite() && (1.0..=16384.0).contains(v))
                });
                let pos_ok = position.is_none_or(|pt| pt.iter().all(|v| v.is_finite()));
                Ok((size_ok && pos_ok).then_some(WindowPlacement {
                    size,
                    maximized,
                    windows,
                    macos,
                    position,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn save_window_placement(&mut self, name: &str, p: &WindowPlacement) -> Result<()> {
        if let Some([w, h]) = p.size
            && (!w.is_finite() || !h.is_finite())
        {
            return Err(Error::invalid("window size must be finite"));
        }
        if let Some([x, y]) = p.position
            && (!x.is_finite() || !y.is_finite())
        {
            return Err(Error::invalid("window position must be finite"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        let (width, height) = p.size.map_or((None, None), |[w, h]| {
            (Some(f64::from(w)), Some(f64::from(h)))
        });
        let (wl, wt, wr, wb) = p.windows.map_or((None, None, None, None), |[l, t, r, b]| {
            (
                Some(i64::from(l)),
                Some(i64::from(t)),
                Some(i64::from(r)),
                Some(i64::from(b)),
            )
        });
        let (px, py) = p.position.map_or((None, None), |[x, y]| {
            (Some(f64::from(x)), Some(f64::from(y)))
        });
        tx.execute(
            "INSERT OR REPLACE INTO windows (name, width, height, maximized, win_left, win_top, win_right, win_bottom, macos, pos_x, pos_y) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![name, width, height, i64::from(p.maximized), wl, wt, wr, wb, p.macos, px, py],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_window_placement(name: &str) -> Result<Option<WindowPlacement>> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => db.window_placement(name),
            None => Ok(None),
        }
    }

    pub fn write_window_placement(name: &str, p: &WindowPlacement) -> Result<()> {
        Self::open()?.save_window_placement(name, p)
    }

    pub fn folders(&self) -> Result<SavedFolders> {
        if !self.is_v2()? {
            return Ok(SavedFolders::default());
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT media, projects, exports FROM folders WHERE id = 1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| {
                Ok(SavedFolders {
                    media: r.get::<_, Option<String>>(0)?.map(PathBuf::from),
                    projects: r.get::<_, Option<String>>(1)?.map(PathBuf::from),
                    exports: r.get::<_, Option<String>>(2)?.map(PathBuf::from),
                })
            })
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(r) => r.map_err(|e| db_err(&self.path, e)),
            None => Ok(SavedFolders::default()),
        }
    }

    pub fn save_folders(&mut self, folders: &SavedFolders) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        let media = folders
            .media
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned());
        let projects = folders
            .projects
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned());
        let exports = folders
            .exports
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned());
        tx.execute(
            "INSERT OR REPLACE INTO folders (id, media, projects, exports) VALUES (1, ?1, ?2, ?3)",
            params![media, projects, exports],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_folders() -> Result<SavedFolders> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => db.folders(),
            None => Ok(SavedFolders::default()),
        }
    }

    pub fn write_folders(folders: &SavedFolders) -> Result<()> {
        Self::open()?.save_folders(folders)
    }

    pub fn pool_options(&self) -> Result<PoolOptions> {
        if !self.is_v2()? {
            return Ok(PoolOptions::default());
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT metadata FROM pool_options WHERE id = 1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| {
                Ok(PoolOptions {
                    metadata: r.get::<_, i64>(0)? != 0,
                })
            })
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(r) => r.map_err(|e| db_err(&self.path, e)),
            None => Ok(PoolOptions::default()),
        }
    }

    pub fn save_pool_options(&mut self, options: &PoolOptions) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO pool_options (id, metadata) VALUES (1, ?1)",
            params![i64::from(options.metadata)],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_pool_options() -> Result<PoolOptions> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => db.pool_options(),
            None => Ok(PoolOptions::default()),
        }
    }

    pub fn write_pool_options(options: &PoolOptions) -> Result<()> {
        Self::open()?.save_pool_options(options)
    }

    pub fn mixer_options(&self) -> Result<MixerOptions> {
        if !self.is_v2()? {
            return Ok(MixerOptions::default());
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT vca FROM mixer_options WHERE id = 1")
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| {
                Ok(MixerOptions {
                    vca: r.get::<_, i64>(0)? != 0,
                })
            })
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(r) => r.map_err(|e| db_err(&self.path, e)),
            None => Ok(MixerOptions::default()),
        }
    }

    pub fn save_mixer_options(&mut self, options: &MixerOptions) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            "INSERT OR REPLACE INTO mixer_options (id, vca) VALUES (1, ?1)",
            params![i64::from(options.vca)],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn load_mixer_options() -> Result<MixerOptions> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => db.mixer_options(),
            None => Ok(MixerOptions::default()),
        }
    }

    pub fn write_mixer_options(options: &MixerOptions) -> Result<()> {
        Self::open()?.save_mixer_options(options)
    }

    fn read_blob_row<T: DeserializeOwned + Default>(&self, table: &str) -> Result<T> {
        let sql = format!("SELECT body FROM {table} WHERE id = 1");
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| db_err(&self.path, e))?;
        let mut rows = stmt
            .query_map([], |r| r.get::<_, Vec<u8>>(0))
            .map_err(|e| db_err(&self.path, e))?;
        match rows.next() {
            Some(row) => {
                let bytes = row.map_err(|e| db_err(&self.path, e))?;
                mp_dec(&self.path, &bytes)
            }
            None => Ok(T::default()),
        }
    }

    fn write_blob_row<T: Serialize>(&mut self, table: &str, value: &T) -> Result<()> {
        let body = mp_enc(value)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| db_err(&self.path, e))?;
        tx.execute(
            &format!("INSERT OR REPLACE INTO {table} (id, body) VALUES (1, ?1)"),
            params![body],
        )
        .map_err(|e| db_err(&self.path, e))?;
        tx.commit().map_err(|e| db_err(&self.path, e))
    }

    pub fn viewer_background(&self) -> Result<ViewerBackground> {
        if !self.is_v2()? {
            return Ok(ViewerBackground::default());
        }
        self.read_blob_row("viewer_background")
    }

    pub fn save_viewer_background(&mut self, background: ViewerBackground) -> Result<()> {
        self.write_blob_row("viewer_background", &background)
    }

    pub fn timeline_options(&self) -> Result<TimelineOptions> {
        if !self.is_v2()? {
            return Ok(TimelineOptions::default());
        }
        self.read_blob_row("timeline_options")
    }

    pub fn save_timeline_options(&mut self, options: &TimelineOptions) -> Result<()> {
        self.write_blob_row("timeline_options", options)
    }

    pub fn load_window_state() -> Result<WindowState> {
        match Self::open_readonly(&vidcut_system::dirs::config())? {
            Some(db) => {
                let timeline = match db.timeline_options() {
                    Ok(v) => v,
                    Err(e) => {
                        vidcut_log::warn!("loading timeline options: {e}");
                        TimelineOptions::default()
                    }
                };
                let viewer_background = match db.viewer_background() {
                    Ok(v) => v,
                    Err(e) => {
                        vidcut_log::warn!("loading viewer background: {e}");
                        ViewerBackground::default()
                    }
                };
                Ok(WindowState {
                    timeline,
                    viewer_background,
                })
            }
            None => Ok(WindowState::default()),
        }
    }

    pub fn write_viewer_background(background: ViewerBackground) -> Result<()> {
        Self::open()?.save_viewer_background(background)
    }

    pub fn write_timeline_options(options: &TimelineOptions) -> Result<()> {
        Self::open()?.save_timeline_options(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_commands::PasteKeyTiming;
    use vidcut_project::time::Rational;

    fn plain(name: &str) -> Register {
        Register {
            name: name.into(),
            clips: Vec::new(),
            fps: Rational::new(24, 1).unwrap(),
            attributes: Vec::new(),
            keyframes: PasteKeyTiming::None,
            ripple: false,
            flags: Vec::new(),
            saved_at: None,
        }
    }

    #[test]
    fn unreadable_global_slot_stays_reported_until_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let db = AppDb::open_in(dir.path()).unwrap();
        db.conn
            .execute(
                "INSERT INTO registers (slot, body) VALUES (2, ?1)",
                params![b"not msgpack".as_slice()],
            )
            .unwrap();
        drop(db);
        assert!(matches!(
            AppDb::registers_in(dir.path()).unwrap()[1],
            Slot::Unreadable(_)
        ));

        let saved = AppDb::set_register_in(dir.path(), 1, Some(&plain("A"))).unwrap();
        assert_eq!(saved[0], Slot::Filled(plain("A")));
        assert!(matches!(saved[1], Slot::Unreadable(_)));

        let cleared = AppDb::set_register_in(dir.path(), 2, None).unwrap();
        assert_eq!(cleared[1], Slot::Empty);
        assert_eq!(
            AppDb::registers_in(dir.path()).unwrap()[0],
            Slot::Filled(plain("A"))
        );
    }

    #[test]
    fn invalid_app_db_file_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), "not sqlite").unwrap();
        assert!(AppDb::registers_in(dir.path()).is_err());
    }

    #[test]
    fn library_enroll_rename_and_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = AppDb::open_in(dir.path()).unwrap();
        let mut lib = db.voices().unwrap();
        assert!(lib.voices.is_empty());
        let (v, created) = lib
            .enroll(
                None,
                Some("Alice"),
                None,
                VoiceSample {
                    secs: 3.0,
                    vector: vec![3.0, 4.0],
                    source: Some("clip1".into()),
                },
                vidcut_project::voices::MODEL,
            )
            .unwrap();
        assert!(created);
        assert_eq!(v.id, "v1");
        let renamed = lib
            .rename("v1", Some("Alice Smith"), Some(Some("#00ff00".into())))
            .unwrap();
        assert_eq!(renamed.name, "Alice Smith");
        assert_eq!(renamed.color.as_deref(), Some("#00ff00"));
        db.voices_change(false, |saved| {
            *saved = lib;
            Ok(())
        })
        .unwrap();
        let mut back = AppDb::open_in(dir.path()).unwrap().voices().unwrap();
        assert_eq!(back.voices.len(), 1);
        assert_eq!(back.voices[0].name, "Alice Smith");
        let removed = back.remove("alice smith").unwrap();
        assert_eq!(removed.id, "v1");
        assert!(back.voices.is_empty());
    }
}
