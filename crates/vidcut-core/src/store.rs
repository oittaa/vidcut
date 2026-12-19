use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockResult, Weak};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::history::{self, HistoryDb, compress_bytes, decompress_bytes};
use vidcut_base::error::{Error, Result};
use vidcut_base::lru::Lru;
use vidcut_commands::history::{Added, HistoryMeta, HistoryStore, Moved, WriteSlice};
use vidcut_commands::project_diff::ProjectDiff;
use vidcut_project::change::Change;
#[cfg(test)]
use vidcut_project::model::MediaId;
use vidcut_project::model::{
    Album, Bus, BusId, BusOrTrack, Canvas, Clip, ClipFilter, ClipId, ColorGroup, Compound, Cue,
    Draft, Duck, Grade, Kept, KeptCompound, Marker, Marks, Media, MediaPool, Memory, NextIds,
    OpenCompound, PathSample, Project, RenderJob, RenderRange, Settings, SharedNode, Sheet,
    Speakers, Still, SubtitleStyle, SubtitleTrack, SubtitleTrackId, Subtitles, SyncGroup,
    TapeMarks, Timed, Timeline, TimelineId, Tool, Track, TrackDynamics, TrackId, TrackKind,
    TrackView, Tracks, Transition, VcaId, VoiceIsolation,
};
use vidcut_project::shared::SharedVec;
use vidcut_system::dirs::windows_absolute;

const APP_ID: i32 = 0x5643_5554;
const SCHEMA_VERSION: i32 = 1;
const BLOB_MIN_SAMPLES: usize = 16;
const BLOB_HASHES_KEPT: usize = 512;
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

enum BlobWeak {
    Samples(Weak<Vec<PathSample>>),
    Frames(Weak<Vec<[f32; 8]>>),
}

type BlobHashCache = Mutex<Lru<usize, (BlobWeak, String), BLOB_HASHES_KEPT>>;

const SCHEMA: &str = "\
PRAGMA page_size = 4096;
PRAGMA application_id = 1447253332;
PRAGMA user_version = 1;
CREATE TABLE meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    rev INTEGER NOT NULL,
    edited INTEGER,
    data TEXT NOT NULL
);
CREATE TABLE media (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE timelines (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE tracks (
    owner INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    kind TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE clips (
    owner INTEGER NOT NULL,
    id INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    layer INTEGER NOT NULL,
    start INTEGER NOT NULL,
    duration INTEGER NOT NULL,
    media_id INTEGER,
    data TEXT NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE subtitles (
    tl_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (tl_id, id)
);
CREATE TABLE cues (
    tl_id INTEGER NOT NULL,
    sub_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    start INTEGER NOT NULL,
    duration INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (tl_id, sub_id, id)
);
CREATE TABLE compounds (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE blobs (
    hash TEXT PRIMARY KEY,
    data BLOB NOT NULL
);
CREATE TABLE registers (
    slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 1 AND 5),
    data TEXT NOT NULL
);
CREATE TABLE history_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    undo_count INTEGER NOT NULL,
    redo_count INTEGER NOT NULL,
    total_steps INTEGER NOT NULL,
    next_step_id INTEGER NOT NULL,
    generation INTEGER NOT NULL,
    external_dirty INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE history_base (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    base_json BLOB
);
CREATE TABLE history_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind INTEGER NOT NULL,
    at_pos INTEGER,
    step_id INTEGER,
    label TEXT,
    step_meta TEXT,
    change_delta BLOB
);
CREATE INDEX idx_history_events_kind_at ON history_events (kind, at_pos, seq DESC);
CREATE TRIGGER tr_meta_i AFTER INSERT ON meta BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_meta_u AFTER UPDATE ON meta BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_meta_d AFTER DELETE ON meta BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_media_i AFTER INSERT ON media BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_media_u AFTER UPDATE ON media BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_media_d AFTER DELETE ON media BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_timelines_i AFTER INSERT ON timelines BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_timelines_u AFTER UPDATE ON timelines BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_timelines_d AFTER DELETE ON timelines BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_tracks_i AFTER INSERT ON tracks BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_tracks_u AFTER UPDATE ON tracks BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_tracks_d AFTER DELETE ON tracks BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_clips_i AFTER INSERT ON clips BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_clips_u AFTER UPDATE ON clips BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_clips_d AFTER DELETE ON clips BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_i AFTER INSERT ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_u AFTER UPDATE ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_d AFTER DELETE ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_i AFTER INSERT ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_u AFTER UPDATE ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_d AFTER DELETE ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_i AFTER INSERT ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_u AFTER UPDATE ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_d AFTER DELETE ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
";

pub struct Loaded {
    pub project: Project,
    pub meta: HistoryMeta,
    pub history: Arc<dyn HistoryStore>,
    pub external_prev: Option<Project>,
}

pub struct Commit {
    pub slices: Vec<WriteSlice>,
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId(u64, u64);

#[cfg(not(unix))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId;

#[cfg(unix)]
fn file_id_of(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some(FileId(meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id_of(path: &Path) -> Option<FileId> {
    path.exists().then_some(FileId)
}

pub struct Store {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
    blob_hashes: BlobHashCache,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish()
    }
}

impl Clone for Store {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            conn: Mutex::new(None),
            blob_hashes: Mutex::new(Lru::new()),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct MetaRow<'a> {
    settings: Cow<'a, Settings>,
    recent: Cow<'a, [TimelineId]>,
    compound_path: Cow<'a, [OpenCompound]>,
    tape_marks: Cow<'a, TapeMarks>,
    next_id: Cow<'a, NextIds>,
    bins: Cow<'a, [String]>,
    groups: Cow<'a, [SyncGroup]>,
    speakers: Cow<'a, Speakers>,
    queue: Cow<'a, [RenderJob]>,
    stills: Cow<'a, [Still]>,
    shared_nodes: Cow<'a, [SharedNode]>,
    albums: Cow<'a, [Album]>,
    color_groups: Cow<'a, [ColorGroup]>,
    memories: Cow<'a, [Memory]>,
}

impl<'a> MetaRow<'a> {
    fn of(p: &'a Project) -> Self {
        let Project {
            rev: _,
            edited: _,
            settings,
            media: _,
            draft: _,
            compounds: _,
            compound_path,
            tape_marks,
            timelines: _,
            recent,
            next_id,
            bins,
            groups,
            speakers,
            queue,
            stills,
            shared_nodes,
            albums,
            color_groups,
            memories,
        } = p;
        Self {
            settings: Cow::Borrowed(settings),
            recent: Cow::Borrowed(recent.as_slice()),
            compound_path: Cow::Borrowed(compound_path.as_slice()),
            tape_marks: Cow::Borrowed(tape_marks),
            next_id: Cow::Borrowed(next_id),
            bins: Cow::Borrowed(bins.as_slice()),
            groups: Cow::Borrowed(groups.as_slice()),
            speakers: Cow::Borrowed(speakers),
            queue: Cow::Borrowed(queue.as_slice()),
            stills: Cow::Borrowed(stills.as_slice()),
            shared_nodes: Cow::Borrowed(shared_nodes.as_slice()),
            albums: Cow::Borrowed(albums.as_slice()),
            color_groups: Cow::Borrowed(color_groups.as_slice()),
            memories: Cow::Borrowed(memories.as_slice()),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TimelineRow<'a> {
    id: TimelineId,
    name: Cow<'a, str>,
    bin: Cow<'a, str>,
    fps: vidcut_project::time::Rational,
    drop_frame: bool,
    start_tc: i64,
    own: Option<Canvas>,
    grade: Cow<'a, Option<Grade>>,
    render: RenderRange,
    clip_filter: Cow<'a, ClipFilter>,
    buses: Cow<'a, Option<Vec<Bus>>>,
    monitor: Option<BusOrTrack>,
    vcas: Cow<'a, [vidcut_project::model::Vca]>,
    automation: bool,
    nested_end: Option<i64>,
    offline_ref: Cow<'a, Option<vidcut_project::model::OfflineRef>>,
    marks: Cow<'a, Marks>,
    markers: Cow<'a, [Marker]>,
}

impl<'a> TimelineRow<'a> {
    fn of(t: &'a Timeline) -> Self {
        let Timeline {
            id,
            name,
            bin,
            own,
            grade,
            render,
            clip_filter,
            buses,
            monitor,
            vcas,
            automation,
            nested_end,
            offline_ref,
            sheet:
                Sheet {
                    fps,
                    drop_frame,
                    start_tc,
                    tracks: _,
                    marks,
                    markers,
                },
            subtitles: _,
        } = t;
        Self {
            id: *id,
            name: Cow::Borrowed(name.as_str()),
            bin: Cow::Borrowed(bin.as_str()),
            fps: *fps,
            drop_frame: *drop_frame,
            start_tc: *start_tc,
            own: *own,
            grade: Cow::Borrowed(grade),
            render: *render,
            clip_filter: Cow::Borrowed(clip_filter),
            buses: Cow::Borrowed(buses),
            monitor: *monitor,
            vcas: Cow::Borrowed(vcas.as_slice()),
            automation: *automation,
            nested_end: *nested_end,
            offline_ref: Cow::Borrowed(offline_ref),
            marks: Cow::Borrowed(marks),
            markers: Cow::Borrowed(markers.as_slice()),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct CompoundRow<'a> {
    id: TimelineId,
    name: Cow<'a, str>,
    bin: Cow<'a, str>,
    removed: bool,
    sequence_id: Cow<'a, str>,
    fps: vidcut_project::time::Rational,
    drop_frame: bool,
    start_tc: i64,
    frames: i64,
    marks: Cow<'a, Marks>,
    markers: Cow<'a, [Marker]>,
    kept_otio: Cow<'a, Option<Kept>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Cow<'a, Option<KeptCompound>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(
        default,
        skip_serializing_if = "vidcut_project::model::MulticamAudio::is_source"
    )]
    multicam_audio: vidcut_project::model::MulticamAudio,
}

impl<'a> CompoundRow<'a> {
    fn of(k: &'a Compound) -> Self {
        let Compound {
            id,
            name,
            bin,
            removed,
            sequence_id,
            frames,
            sheet:
                Sheet {
                    fps,
                    drop_frame,
                    start_tc,
                    tracks: _,
                    marks,
                    markers,
                },
            kept_otio,
            kept,
            multicam,
            multicam_audio,
        } = k;
        Self {
            id: *id,
            name: Cow::Borrowed(name.as_str()),
            bin: Cow::Borrowed(bin.as_str()),
            removed: *removed,
            sequence_id: Cow::Borrowed(sequence_id.as_str()),
            fps: *fps,
            drop_frame: *drop_frame,
            start_tc: *start_tc,
            frames: *frames,
            marks: Cow::Borrowed(marks),
            markers: Cow::Borrowed(markers.as_slice()),
            kept_otio: Cow::Borrowed(kept_otio),
            kept: Cow::Borrowed(kept),
            multicam: *multicam,
            multicam_audio: *multicam_audio,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TrackRow<'a> {
    kind: TrackKind,
    locked: bool,
    muted: bool,
    solo: bool,
    solo_safe: bool,
    volume_db: f64,
    voice_isolation: Option<VoiceIsolation>,
    dialogue_leveler: Option<vidcut_project::model::DialogueLeveler>,
    duck: Cow<'a, Option<Duck>>,
    inserts: Cow<'a, [vidcut_project::model::Insert]>,
    effects_in: bool,
    effects_order: vidcut_project::model::EffectsOrder,
    trim_db: f64,
    polarity: bool,
    equalizer: Cow<'a, Option<vidcut_project::model::TrackEqualizer>>,
    dynamics: Cow<'a, Option<TrackDynamics>>,
    pan: f64,
    pan_on: bool,
    video_enabled: bool,
    format: vidcut_project::model::TrackFormat,
    outputs: Cow<'a, [BusId]>,
    sends: Cow<'a, [vidcut_project::model::BusSend]>,
    vca: Option<VcaId>,
    automation: Cow<'a, vidcut_project::automation::Automation>,
    automation_armed: bool,
    name: Cow<'a, Option<String>>,
    sync_lock: bool,
    auto_select: bool,
    color: Cow<'a, Option<String>>,
    position_lock: bool,
    transitions: Cow<'a, [Transition]>,
    render_cache: bool,
    monitor: bool,
    adc: bool,
}

impl<'a> TrackRow<'a> {
    fn of(track: TrackView<'a>) -> Self {
        let Track {
            id: _,
            kind,
            clips: _,
            layers: _,
            locked,
            muted,
            solo,
            solo_safe,
            volume_db,
            voice_isolation,
            dialogue_leveler,
            duck,
            inserts,
            effects_in,
            effects_order,
            trim_db,
            polarity,
            equalizer,
            dynamics,
            pan,
            pan_on,
            video_enabled,
            format,
            outputs,
            sends,
            vca,
            automation,
            automation_armed,
            name,
            sync_lock,
            auto_select,
            color,
            position_lock,
            transitions,
            render_cache,
            monitor,
            adc,
        } = track.head;
        Self {
            kind: *kind,
            locked: *locked,
            muted: *muted,
            solo: *solo,
            solo_safe: *solo_safe,
            volume_db: *volume_db,
            voice_isolation: *voice_isolation,
            dialogue_leveler: *dialogue_leveler,
            duck: Cow::Borrowed(duck),
            inserts: Cow::Borrowed(inserts.as_slice()),
            effects_in: *effects_in,
            effects_order: *effects_order,
            trim_db: *trim_db,
            polarity: *polarity,
            equalizer: Cow::Borrowed(equalizer),
            dynamics: Cow::Borrowed(dynamics),
            pan: *pan,
            pan_on: *pan_on,
            video_enabled: *video_enabled,
            format: *format,
            outputs: Cow::Borrowed(outputs.as_slice()),
            sends: Cow::Borrowed(sends.as_slice()),
            vca: *vca,
            automation: Cow::Borrowed(automation),
            automation_armed: *automation_armed,
            name: Cow::Borrowed(name),
            sync_lock: *sync_lock,
            auto_select: *auto_select,
            color: Cow::Borrowed(color),
            position_lock: *position_lock,
            transitions: Cow::Borrowed(transitions),
            render_cache: *render_cache,
            monitor: *monitor,
            adc: *adc,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct SubtitleTrackRow<'a> {
    name: Cow<'a, Option<String>>,
    language: Cow<'a, Option<String>>,
    shown: bool,
    destination: bool,
    locked: bool,
    style: Cow<'a, SubtitleStyle>,
}

impl<'a> SubtitleTrackRow<'a> {
    fn of(s: &'a SubtitleTrack) -> Self {
        let SubtitleTrack {
            id: _,
            name,
            language,
            shown,
            destination,
            locked,
            style,
            cues: _,
        } = s;
        Self {
            name: Cow::Borrowed(name),
            language: Cow::Borrowed(language),
            shown: *shown,
            destination: *destination,
            locked: *locked,
            style: Cow::Borrowed(style),
        }
    }
}

fn configure_journal(conn: &Connection, remote: bool, writable: bool) -> rusqlite::Result<()> {
    if writable {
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
    }
    if remote {
        conn.execute_batch("PRAGMA cache_spill = OFF;")?;
    }
    conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA temp_store = MEMORY;")
}

pub(crate) fn settle(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
}

fn configure_conn(conn: &Connection, path: &Path, writable: bool) -> rusqlite::Result<()> {
    configure_journal(conn, vidcut_system::dirs::on_network(path), writable)
}

fn verify_db(conn: &Connection, path: &Path) -> Result<()> {
    let invalid = || Error::invalid(format!("{} is not a vidcut project", path.display()));
    let app_id: i32 = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|_| invalid())?;
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|_| invalid())?;
    if app_id != APP_ID || version != SCHEMA_VERSION {
        return Err(invalid());
    }
    Ok(())
}

fn open_with(path: &Path, flags: OpenFlags, writable: bool) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| open_err(path, e))?;
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(|e| open_err(path, e))?;
    verify_db(&conn, path)?;
    configure_conn(&conn, path, writable).map_err(|e| open_err(path, e))?;
    Ok(conn)
}

pub(crate) fn open_conn(path: &Path) -> Result<Connection> {
    open_with(path, OpenFlags::SQLITE_OPEN_READ_WRITE, true)
}

fn open_ro_or_rw(path: &Path) -> Result<Connection> {
    open_conn(path).or_else(|_| open_with(path, OpenFlags::SQLITE_OPEN_READ_ONLY, false))
}

pub(crate) fn query_data_version(conn: &Connection, path: &Path) -> Result<i64> {
    conn.query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(|e| open_err(path, e))
}

fn read_tx<T>(
    conn: &mut Connection,
    path: &Path,
    f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let tx = conn.transaction().map_err(|e| sqlite_err(path, e))?;
    let out = f(&tx)?;
    tx.commit().map_err(|e| sqlite_err(path, e))?;
    Ok(out)
}

fn open_err(path: &Path, e: rusqlite::Error) -> Error {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt) => {
            Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
        }
        _ => sqlite_err(path, e),
    }
}

pub(crate) fn sqlite_err(path: &Path, e: rusqlite::Error) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

fn json_err(e: serde_json::Error) -> Error {
    Error::internal(e.to_string())
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

impl Store {
    pub fn create(path: &Path, project: &Project) -> Result<Self> {
        if path.exists() {
            return Err(Error::invalid(format!("{} already exists", path.display())));
        }
        Self::replace(path, project)
    }

    pub fn replace(path: &Path, project: &Project) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| io(path, e))?;
        let dir = vidcut_system::dirs::canonical(parent).map_err(|e| io(path, e))?;
        let (temp, handle) = vidcut_system::temp::file(path).map_err(|e| io(path, e))?;
        drop(handle);
        {
            let mut conn = Connection::open_with_flags(
                temp.path(),
                OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| sqlite_err(temp.path(), e))?;
            conn.execute_batch(SCHEMA)
                .map_err(|e| sqlite_err(temp.path(), e))?;
            configure_conn(&conn, temp.path(), true).map_err(|e| sqlite_err(temp.path(), e))?;
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(temp.path(), e))?;
            sync_project(&tx, &dir, None, project, None)?;
            let mut rel = project.clone();
            relativize_project(&mut rel, &dir);
            HistoryDb::init_meta_in(&tx, &rel)?;
            clear_dirty(&tx, temp.path())?;
            tx.commit().map_err(|e| sqlite_err(temp.path(), e))?;
            if !vidcut_system::dirs::on_network(temp.path()) {
                conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                    .map_err(|e| sqlite_err(temp.path(), e))?;
            }
        }
        let _ = std::fs::remove_file(sidecar(temp.path(), "-wal"));
        let _ = std::fs::remove_file(sidecar(temp.path(), "-shm"));
        let _ = std::fs::remove_file(sidecar(path, "-wal"));
        let _ = std::fs::remove_file(sidecar(path, "-shm"));
        temp.keep(path).map_err(|e| io(path, e))?;
        Self::open(path)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let path = vidcut_system::dirs::canonical(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::not_found(format!("no project file {}", path.display()))
            } else {
                io(path, e)
            }
        })?;
        Ok(Self {
            path,
            conn: Mutex::new(None),
            blob_hashes: Mutex::new(Lru::new()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("/"))
    }

    fn history_db(&self) -> HistoryDb {
        HistoryDb::new(self.path.clone())
    }

    pub fn close(&self) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut conn) = guard.take() else {
            return;
        };
        if let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            && gc_blobs(&tx).is_ok()
        {
            let _ = tx.commit();
        }
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    fn with_conn<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(open_conn(&self.path)?);
        }
        let conn = guard.as_mut().expect("connection opened");
        f(conn)
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn try_conn(&self) -> TryLockResult<MutexGuard<'_, Option<Connection>>> {
        self.conn.try_lock()
    }

    pub(crate) fn file_id(&self) -> Option<FileId> {
        file_id_of(&self.path)
    }

    pub(crate) fn read_in<T>(
        &self,
        conn: &Connection,
        f: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| sqlite_err(&self.path, e))?;
        let out = f(&tx)?;
        tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
        Ok(out)
    }

    pub fn load(&self) -> Result<Loaded> {
        self.with_conn(|conn| self.read_in(conn, |conn| self.load_in(conn)))
    }

    pub(crate) fn load_in(&self, conn: &Connection) -> Result<Loaded> {
        let project =
            load_project_from_conn(conn, &self.path, self.dir(), Some(&self.blob_hashes))?;
        let meta = HistoryDb::read_meta_in(conn)?;
        let external_prev = meta
            .external_dirty
            .then(|| HistoryDb::last_saved_in(conn, self.dir()))
            .flatten();
        Ok(Loaded {
            project,
            meta,
            history: Arc::new(self.history_db()),
            external_prev,
        })
    }

    pub fn rev(&self) -> Result<u64> {
        open_ro_or_rw(&self.path)?
            .query_row("SELECT rev FROM meta WHERE id = 1", [], |r| r.get(0))
            .map_err(|e| {
                Error::invalid(format!(
                    "{} is not a vidcut project: {e}",
                    self.path.display()
                ))
            })
    }

    pub fn load_project(&self) -> Result<Loaded> {
        let mut conn = open_ro_or_rw(&self.path)?;
        let (project, meta) = read_tx(&mut conn, &self.path, |tx| {
            let project =
                load_project_from_conn(tx, &self.path, self.dir(), Some(&self.blob_hashes))?;
            Ok((project, HistoryDb::read_meta_in(tx)?))
        })?;
        Ok(Loaded {
            project,
            meta,
            history: Arc::new(self.history_db()),
            external_prev: None,
        })
    }

    pub fn history(&self) -> Result<(Arc<dyn HistoryStore>, HistoryMeta)> {
        let db = self.history_db();
        let meta = db.meta()?;
        Ok((Arc::new(db), meta))
    }

    pub fn transact<T>(&self, f: impl FnOnce(Loaded) -> Result<(T, Option<Commit>)>) -> Result<T> {
        let (out, compact) = {
            let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            if guard.is_none() {
                *guard = Some(open_conn(&self.path)?);
            }
            let conn = guard.as_mut().expect("connection opened");
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            let loaded = self.load_in(&tx)?;
            let mut needs_full_sync = loaded.meta.external_dirty;
            let (out, commit) = f(loaded)?;
            let Some(commit) = commit else {
                return Ok(out);
            };
            if commit.slices.is_empty() {
                return Ok(out);
            }
            let mut last_meta = None;
            for slice in &commit.slices {
                let diff = if needs_full_sync {
                    None
                } else {
                    slice.diff.as_ref()
                };
                let (meta, _) =
                    self.write(&tx, diff, &slice.project, &slice.moves, slice.generation)?;
                needs_full_sync = false;
                last_meta = Some(meta);
            }
            tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
            settle(conn);
            let meta = last_meta.expect("non-empty slices");
            (out, history::due(&meta))
        };
        if compact {
            let _ = self.compact();
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn save(&self, commit: &Commit) -> Result<(HistoryMeta, Vec<Added>)> {
        self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            if commit.slices.is_empty() {
                let meta = HistoryDb::read_meta_in(&tx)?;
                return Ok((meta, Vec::new()));
            }
            let mut last_meta = None;
            let mut all_added = Vec::new();
            for slice in &commit.slices {
                let (meta, added) = self.write(
                    &tx,
                    slice.diff.as_ref(),
                    &slice.project,
                    &slice.moves,
                    slice.generation,
                )?;
                all_added.extend(added);
                last_meta = Some(meta);
            }
            tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
            settle(conn);
            Ok((last_meta.expect("non-empty slices"), all_added))
        })
    }

    pub(crate) fn write(
        &self,
        conn: &Connection,
        diff: Option<&ProjectDiff>,
        project: &Project,
        moves: &[Moved],
        generation: u64,
    ) -> Result<(HistoryMeta, Vec<Added>)> {
        sync_project(conn, self.dir(), diff, project, Some(&self.blob_hashes))?;
        let meta = HistoryDb::read_meta_in(conn)?;
        if generation != meta.generation {
            let mut u = meta.undo;
            let mut r = meta.redo;
            for m in moves {
                match m {
                    Moved::Step(_) => {
                        u += 1;
                        r = 0;
                    }
                    Moved::Undo(n) => {
                        if (*n as usize) > u {
                            return Err(Error::conflict("history was compacted past this undo"));
                        }
                        u -= *n as usize;
                        r += *n as usize;
                    }
                    Moved::Redo(n) => {
                        let step = (*n as usize).min(r);
                        u += step;
                        r -= step;
                    }
                    Moved::Mark(_) | Moved::Unmark(_) => {}
                }
            }
        }
        let written = match moves.is_empty() {
            true => (meta, Vec::new()),
            false => HistoryDb::append_in(conn, self.dir(), &meta, moves)?,
        };
        clear_dirty(conn, &self.path)?;
        Ok(written)
    }

    pub fn compact(&self) -> Result<()> {
        self.history_db().compact()
    }

    pub fn registers(&self) -> Result<vidcut_commands::registers::Slots> {
        self.with_conn(|conn| {
            read_tx(conn, &self.path, |tx| {
                let mut slots = vidcut_commands::registers::empty_slots();
                let mut stmt = tx
                    .prepare_cached("SELECT slot, data FROM registers ORDER BY slot ASC")
                    .map_err(|e| sqlite_err(&self.path, e))?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                    .map_err(|e| sqlite_err(&self.path, e))?;
                for row in rows {
                    let (slot, data) = row.map_err(|e| sqlite_err(&self.path, e))?;
                    if let Ok(slot_u8) = u8::try_from(slot)
                        && let Ok(idx) = vidcut_commands::registers::check_slot(slot_u8)
                    {
                        slots[idx] = vidcut_commands::registers::Slot::parse(&data);
                    }
                }
                Ok(slots)
            })
        })
    }

    pub fn set_register(
        &self,
        slot: u8,
        reg: Option<&vidcut_commands::registers::Register>,
    ) -> Result<vidcut_commands::registers::Slots> {
        vidcut_commands::registers::check_slot(slot)?;
        self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            match reg {
                Some(r) => {
                    let data = serde_json::to_string(r).map_err(json_err)?;
                    tx.execute(
                        "INSERT OR REPLACE INTO registers (slot, data) VALUES (?1, ?2)",
                        params![i64::from(slot), data],
                    )
                    .map_err(|e| sqlite_err(&self.path, e))?;
                }
                None => {
                    tx.execute(
                        "DELETE FROM registers WHERE slot = ?1",
                        params![i64::from(slot)],
                    )
                    .map_err(|e| sqlite_err(&self.path, e))?;
                }
            }
            tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
            settle(conn);
            Ok(())
        })?;
        self.registers()
    }
}

struct SqlU64(u64);

impl<'de> serde::Deserializer<'de> for SqlU64 {
    type Error = serde::de::value::Error;

    fn is_human_readable(&self) -> bool {
        false
    }

    fn deserialize_any<V: serde::de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Self::Error> {
        visitor.visit_u64(self.0)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

fn from_sql_id<T: serde::de::DeserializeOwned>(path: &Path, n: u64) -> Result<T> {
    T::deserialize(SqlU64(n))
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))
}

fn sql_id<T: Serialize>(id: T) -> u64 {
    struct Put;
    macro_rules! unsupported {
        ($($name:ident($($ty:ty),*)),* $(,)?) => {
            $(fn $name(self, $(_: $ty),*) -> std::result::Result<u64, serde::de::value::Error> {
                Err(serde::ser::Error::custom("expected u64"))
            })*
        };
    }
    impl serde::Serializer for Put {
        type Ok = u64;
        type Error = serde::de::value::Error;
        type SerializeSeq = serde::ser::Impossible<u64, Self::Error>;
        type SerializeTuple = serde::ser::Impossible<u64, Self::Error>;
        type SerializeTupleStruct = serde::ser::Impossible<u64, Self::Error>;
        type SerializeTupleVariant = serde::ser::Impossible<u64, Self::Error>;
        type SerializeMap = serde::ser::Impossible<u64, Self::Error>;
        type SerializeStruct = serde::ser::Impossible<u64, Self::Error>;
        type SerializeStructVariant = serde::ser::Impossible<u64, Self::Error>;

        fn is_human_readable(&self) -> bool {
            false
        }

        fn serialize_u64(self, v: u64) -> std::result::Result<u64, Self::Error> {
            Ok(v)
        }

        unsupported!(
            serialize_bool(bool),
            serialize_i8(i8),
            serialize_i16(i16),
            serialize_i32(i32),
            serialize_i64(i64),
            serialize_u8(u8),
            serialize_u16(u16),
            serialize_u32(u32),
            serialize_f32(f32),
            serialize_f64(f64),
            serialize_char(char),
            serialize_str(&str),
            serialize_bytes(&[u8]),
            serialize_none(),
            serialize_unit(),
            serialize_unit_struct(&'static str),
            serialize_unit_variant(&'static str, u32, &'static str),
        );

        fn serialize_some<V: ?Sized + Serialize>(
            self,
            _: &V,
        ) -> std::result::Result<u64, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_newtype_struct<V: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: &V,
        ) -> std::result::Result<u64, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_newtype_variant<V: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: &V,
        ) -> std::result::Result<u64, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_seq(
            self,
            _: Option<usize>,
        ) -> std::result::Result<Self::SerializeSeq, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_tuple(
            self,
            _: usize,
        ) -> std::result::Result<Self::SerializeTuple, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_tuple_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> std::result::Result<Self::SerializeTupleStruct, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_tuple_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> std::result::Result<Self::SerializeTupleVariant, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_map(
            self,
            _: Option<usize>,
        ) -> std::result::Result<Self::SerializeMap, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> std::result::Result<Self::SerializeStruct, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
        fn serialize_struct_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> std::result::Result<Self::SerializeStructVariant, Self::Error> {
            Err(serde::ser::Error::custom("expected u64"))
        }
    }
    id.serialize(Put).expect("numbered id")
}

fn clear_dirty(conn: &Connection, path: &Path) -> Result<()> {
    conn.execute(
        "UPDATE history_meta SET external_dirty = 0 WHERE id = 1 AND external_dirty != 0",
        [],
    )
    .map_err(|e| sqlite_err(path, e))?;
    Ok(())
}

fn load_project_from_conn(
    conn: &Connection,
    path: &Path,
    dir: &Path,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<Project> {
    let (rev, edited, meta_json): (u64, Option<u64>, String) = conn
        .query_row("SELECT rev, edited, data FROM meta WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;
    let meta: MetaRow = serde_json::from_str(&meta_json)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;

    let media = {
        let mut stmt = conn
            .prepare_cached("SELECT data FROM media ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| sqlite_err(path, e))?;
        let wrong =
            |e: String| Error::invalid(format!("{} is not a vidcut project: {e}", path.display()));
        let mut out = MediaPool::default();
        for row in rows {
            let s = row.map_err(|e| sqlite_err(path, e))?;
            let m: Media = serde_json::from_str(&s).map_err(|e| wrong(e.to_string()))?;
            out.put(m).map_err(wrong)?;
        }
        out
    };

    let mut frame_cache: HashMap<String, Arc<Vec<[f32; 8]>>> = HashMap::new();
    let mut sample_cache: HashMap<String, Arc<Vec<PathSample>>> = HashMap::new();
    let mut clips_by: HashMap<(TimelineId, TrackId, usize), Vec<Timed>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached(
                "SELECT owner, id, track_id, layer, data, start FROM clips ORDER BY start ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: ClipId = from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let track_id: TrackId = from_sql_id(path, r.get(2).map_err(|e| sqlite_err(path, e))?)?;
            let layer: usize = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let clip = decode_clip(
                conn,
                path,
                (id, &raw),
                &mut frame_cache,
                &mut sample_cache,
                blob_hashes,
            )?;
            let start = r.get(5).map_err(|e| sqlite_err(path, e))?;
            clips_by
                .entry((owner, track_id, layer))
                .or_default()
                .push(Timed { start, clip });
        }
    }

    let mut tracks_by: HashMap<TimelineId, Tracks> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT owner, id, data FROM tracks ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: TrackId = from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let tr: TrackRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let clips = clips_by.remove(&(owner, id, 0)).unwrap_or_default();
            let mut layers = Vec::new();
            while let Some(l) = clips_by.remove(&(owner, id, layers.len() + 1)) {
                layers.push(l.into());
            }
            tracks_by.entry(owner).or_default().push(Track {
                id,
                kind: tr.kind,
                clips: clips.into(),
                layers,
                locked: tr.locked,
                muted: tr.muted,
                solo: tr.solo,
                solo_safe: tr.solo_safe,
                volume_db: tr.volume_db,
                voice_isolation: tr.voice_isolation,
                dialogue_leveler: tr.dialogue_leveler,
                duck: tr.duck.into_owned(),
                inserts: tr.inserts.into_owned(),
                effects_in: tr.effects_in,
                effects_order: tr.effects_order,
                trim_db: tr.trim_db,
                polarity: tr.polarity,
                equalizer: tr.equalizer.into_owned(),
                dynamics: tr.dynamics.into_owned(),
                pan: tr.pan,
                pan_on: tr.pan_on,
                video_enabled: tr.video_enabled,
                format: tr.format,
                outputs: tr.outputs.into_owned(),
                sends: tr.sends.into_owned(),
                vca: tr.vca,
                automation: tr.automation.into_owned(),
                automation_armed: tr.automation_armed,
                name: tr.name.into_owned(),
                sync_lock: tr.sync_lock,
                auto_select: tr.auto_select,
                color: tr.color.into_owned(),
                position_lock: tr.position_lock,
                transitions: tr.transitions.into_owned().into(),
                render_cache: tr.render_cache,
                monitor: tr.monitor,
                adc: tr.adc,
            });
        }
    }

    let mut cues_by: HashMap<(TimelineId, SubtitleTrackId), Vec<Cue>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT tl_id, sub_id, data FROM cues ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let sub_id: SubtitleTrackId =
                from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let cue: Cue = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            cues_by.entry((tl_id, sub_id)).or_default().push(cue);
        }
    }

    let mut subs_by: HashMap<TimelineId, Subtitles> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT tl_id, id, data FROM subtitles ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: SubtitleTrackId =
                from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let sr: SubtitleTrackRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let cues = cues_by.remove(&(tl_id, id)).unwrap_or_default();
            subs_by.entry(tl_id).or_default().push(SubtitleTrack {
                id,
                name: sr.name.into_owned(),
                language: sr.language.into_owned(),
                shown: sr.shown,
                destination: sr.destination,
                locked: sr.locked,
                style: sr.style.into_owned(),
                cues: cues.into(),
            });
        }
    }

    let timelines: Vec<Timeline> = {
        let mut stmt = conn
            .prepare_cached("SELECT data FROM timelines ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| sqlite_err(path, e))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| sqlite_err(path, e))?;
            let tr: TimelineRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let tracks = tracks_by.remove(&tr.id).unwrap_or_default();
            let subtitles = subs_by.remove(&tr.id).unwrap_or_default();
            out.push(Timeline {
                id: tr.id,
                name: tr.name.into_owned(),
                bin: tr.bin.into_owned(),
                own: tr.own,
                grade: tr.grade.into_owned(),
                render: tr.render,
                clip_filter: tr.clip_filter.into_owned(),
                buses: tr.buses.into_owned(),
                monitor: tr.monitor,
                vcas: tr.vcas.into_owned(),
                automation: tr.automation,
                nested_end: tr.nested_end,
                offline_ref: tr.offline_ref.into_owned(),
                sheet: Sheet {
                    fps: tr.fps,
                    drop_frame: tr.drop_frame,
                    start_tc: tr.start_tc,
                    tracks,
                    marks: tr.marks.into_owned(),
                    markers: tr.markers.into_owned().into(),
                },
                subtitles,
            });
        }
        out
    };

    let compounds: Vec<Compound> = {
        let mut stmt = conn
            .prepare_cached("SELECT data FROM compounds ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| sqlite_err(path, e))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| sqlite_err(path, e))?;
            let kr: CompoundRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let tracks = tracks_by.remove(&kr.id).unwrap_or_default();
            out.push(Compound {
                id: kr.id,
                name: kr.name.into_owned(),
                bin: kr.bin.into_owned(),
                removed: kr.removed,
                sequence_id: kr.sequence_id.into_owned(),
                frames: kr.frames,
                sheet: Sheet {
                    fps: kr.fps,
                    drop_frame: kr.drop_frame,
                    start_tc: kr.start_tc,
                    tracks,
                    marks: kr.marks.into_owned(),
                    markers: kr.markers.into_owned().into(),
                },
                kept_otio: kr.kept_otio.into_owned(),
                kept: kr.kept.into_owned(),
                multicam: kr.multicam,
                multicam_audio: kr.multicam_audio,
            });
        }
        out
    };

    let mut project = Project {
        rev,
        edited,
        settings: meta.settings.into_owned(),
        media,
        draft: Draft::default(),
        compounds: compounds.into(),
        compound_path: meta.compound_path.into_owned(),
        tape_marks: meta.tape_marks.into_owned(),
        timelines: timelines.into(),
        recent: meta.recent.into_owned(),
        next_id: meta.next_id.into_owned(),
        bins: meta.bins.into_owned(),
        groups: meta.groups.into_owned().into(),
        speakers: meta.speakers.into_owned(),
        queue: meta.queue.into_owned().into(),
        stills: meta.stills.into_owned().into(),
        shared_nodes: meta.shared_nodes.into_owned().into(),
        albums: meta.albums.into_owned().into(),
        color_groups: meta.color_groups.into_owned().into(),
        memories: meta.memories.into_owned().into(),
    };
    resolve_paths(&mut project, dir);
    Ok(project)
}

fn sync_project(
    tx: &Connection,
    dir: &Path,
    diff: Option<&vidcut_commands::project_diff::ProjectDiff>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    if diff.is_none_or(|d| d.meta_changed) {
        let mut row = MetaRow::of(new);
        relativize_settings(row.settings.to_mut(), dir);
        let data = serde_json::to_string(&row).map_err(json_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (id, rev, edited, data) VALUES (1, ?1, ?2, ?3)",
            params![new.rev, new.edited, data],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    } else if diff.is_some_and(|d| d.rev_changed) {
        tx.execute(
            "UPDATE meta SET rev = ?1, edited = ?2 WHERE id = 1",
            params![new.rev, new.edited],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    }

    sync_media(tx, dir, diff.map(|d| &d.media), &new.media)?;
    if diff.is_none() {
        for table in [
            "cues",
            "subtitles",
            "clips",
            "tracks",
            "timelines",
            "compounds",
        ] {
            tx.execute(&format!("DELETE FROM {table}"), [])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    if let Some(d) = diff {
        delete_gone_sheets(tx, d)?;
    }
    sync_timelines(tx, diff.map(|d| &d.timelines), new, blob_hashes)?;
    sync_compounds(tx, diff.map(|d| &d.compounds), new, blob_hashes)?;
    Ok(())
}

fn delete_gone_sheets(
    tx: &Connection,
    diff: &vidcut_commands::project_diff::ProjectDiff,
) -> Result<()> {
    let run = |sql: &str, id: u64| {
        tx.execute(sql, params![id])
            .map_err(|e| Error::internal(e.to_string()))
    };
    for &tid in &diff.timelines.removed {
        let id = sql_id(tid);
        run("DELETE FROM cues WHERE tl_id = ?1", id)?;
        run("DELETE FROM subtitles WHERE tl_id = ?1", id)?;
        run("DELETE FROM clips WHERE owner = ?1", id)?;
        run("DELETE FROM tracks WHERE owner = ?1", id)?;
        run("DELETE FROM timelines WHERE id = ?1", id)?;
    }
    for &kid in &diff.compounds.removed {
        let id = sql_id(kid);
        run("DELETE FROM clips WHERE owner = ?1", id)?;
        run("DELETE FROM tracks WHERE owner = ?1", id)?;
        run("DELETE FROM compounds WHERE id = ?1", id)?;
    }
    Ok(())
}

fn sync_media(
    tx: &Connection,
    dir: &Path,
    diff: Option<&vidcut_commands::project_diff::MediaDiff>,
    new: &MediaPool,
) -> Result<()> {
    if let Some(diff) = diff {
        if !diff.changed {
            return Ok(());
        }
        let mut del = tx
            .prepare_cached("DELETE FROM media WHERE id = ?1")
            .map_err(|e| Error::internal(e.to_string()))?;
        for &id in &diff.removed {
            del.execute(params![sql_id(id)])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
        let mut ins = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO media (id, ord, path, name, bin, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for &(id, ord) in diff
            .added
            .iter()
            .chain(&diff.modified)
            .chain(&diff.reordered)
        {
            let Some(m) = new.get(id) else {
                continue;
            };
            let mut rel = m.clone();
            relativize_media(&mut rel, dir);
            let data = serde_json::to_string(&rel).map_err(json_err)?;
            ins.execute(params![
                sql_id(rel.id),
                ord as i64,
                rel.path.to_string_lossy().as_ref(),
                rel.name,
                rel.bin,
                data,
            ])
            .map_err(|e| Error::internal(e.to_string()))?;
        }
        return Ok(());
    }
    tx.execute("DELETE FROM media", [])
        .map_err(|e| Error::internal(e.to_string()))?;
    let mut ins = tx
        .prepare_cached(
            "INSERT INTO media (id, ord, path, name, bin, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (ord, m) in new.iter().enumerate() {
        let mut rel = m.clone();
        relativize_media(&mut rel, dir);
        let data = serde_json::to_string(&rel).map_err(json_err)?;
        ins.execute(params![
            sql_id(rel.id),
            ord as i64,
            rel.path.to_string_lossy().as_ref(),
            rel.name,
            rel.bin,
            data,
        ])
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    Ok(())
}

fn sync_timelines(
    tx: &Connection,
    diff: Option<&vidcut_commands::project_diff::SheetListDiff<TimelineId>>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let write_row = |ord: usize, new_t: &Timeline| -> Result<()> {
        let row = TimelineRow::of(new_t);
        let data = serde_json::to_string(&row).map_err(json_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO timelines (id, ord, name, bin, data) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![sql_id(new_t.id), ord as i64, new_t.name, new_t.bin, data],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
        Ok(())
    };
    let Some(diff) = diff else {
        for (ord, new_t) in new.timelines.iter().enumerate() {
            write_row(ord, new_t)?;
            sync_tracks(tx, new_t.id, None, &new_t.sheet.tracks, blob_hashes)?;
            sync_subtitles(tx, new_t.id, None, &new_t.subtitles)?;
        }
        return Ok(());
    };
    for &(id, ord) in &diff.added {
        let new_t = &new.timelines[ord];
        debug_assert_eq!(new_t.id, id);
        write_row(ord, new_t)?;
        sync_tracks(tx, new_t.id, None, &new_t.sheet.tracks, blob_hashes)?;
        sync_subtitles(tx, new_t.id, None, &new_t.subtitles)?;
    }
    for entry in &diff.modified {
        let new_t = &new.timelines[entry.ord];
        debug_assert_eq!(new_t.id, entry.id);
        if entry.ord_changed || entry.meta_changed {
            write_row(entry.ord, new_t)?;
        }
        if let Some(sheet) = &entry.sheet {
            sync_tracks(tx, new_t.id, Some(sheet), &new_t.sheet.tracks, blob_hashes)?;
            sync_subtitles(tx, new_t.id, Some(sheet), &new_t.subtitles)?;
        }
    }
    Ok(())
}

fn sync_compounds(
    tx: &Connection,
    diff: Option<&vidcut_commands::project_diff::SheetListDiff<TimelineId>>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let write_row = |ord: usize, new_k: &Compound| -> Result<()> {
        let row = CompoundRow::of(new_k);
        let data = serde_json::to_string(&row).map_err(json_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO compounds (id, ord, name, data) VALUES (?1, ?2, ?3, ?4)",
            params![sql_id(new_k.id), ord as i64, new_k.name, data],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
        Ok(())
    };
    let Some(diff) = diff else {
        for (ord, new_k) in new.compounds.iter().enumerate() {
            write_row(ord, new_k)?;
            sync_tracks(tx, new_k.id, None, &new_k.sheet.tracks, blob_hashes)?;
        }
        return Ok(());
    };
    for &(id, ord) in &diff.added {
        let new_k = &new.compounds[ord];
        debug_assert_eq!(new_k.id, id);
        write_row(ord, new_k)?;
        sync_tracks(tx, new_k.id, None, &new_k.sheet.tracks, blob_hashes)?;
    }
    for entry in &diff.modified {
        let new_k = &new.compounds[entry.ord];
        debug_assert_eq!(new_k.id, entry.id);
        if entry.ord_changed || entry.meta_changed {
            write_row(entry.ord, new_k)?;
        }
        if let Some(sheet) = &entry.sheet {
            sync_tracks(tx, new_k.id, Some(sheet), &new_k.sheet.tracks, blob_hashes)?;
        }
    }
    Ok(())
}

fn upsert_track(tx: &Connection, owner: TimelineId, ord: usize, tr: TrackView<'_>) -> Result<()> {
    let row = TrackRow::of(tr);
    let kind = match tr.kind {
        TrackKind::Video => "video",
        TrackKind::Audio => "audio",
    };
    let data = serde_json::to_string(&row).map_err(json_err)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO tracks (owner, id, ord, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        sql_id(owner),
        sql_id(tr.id),
        ord as i64,
        kind,
        data
    ])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn sync_tracks(
    tx: &Connection,
    owner: TimelineId,
    diff: Option<&vidcut_commands::project_diff::SheetDiff>,
    new: &Tracks,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let Some(diff) = diff else {
        for (ord, t) in new.iter().enumerate() {
            upsert_track(tx, owner, ord, t)?;
            for (layer, row) in (0..).map_while(|k| Some((k, t.row(k)?))) {
                for c in row {
                    put_clip(tx, owner, (t.id, layer), c, blob_hashes)?;
                }
            }
        }
        return Ok(());
    };
    if !diff.tracks_changed {
        return Ok(());
    }
    for &id in &diff.tracks_removed {
        tx.execute(
            "DELETE FROM tracks WHERE owner = ?1 AND id = ?2",
            params![sql_id(owner), sql_id(id)],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    for &(id, ord) in diff
        .tracks_added
        .iter()
        .chain(&diff.tracks_meta_changed)
        .chain(&diff.tracks_reordered)
    {
        let t = new.at(ord);
        debug_assert_eq!(t.id, id);
        upsert_track(tx, owner, ord, t)?;
    }
    for &(clip_id, track_id, layer, start) in &diff.clips_moved {
        tx.prepare_cached(
            "UPDATE clips SET track_id = ?1, layer = ?2, start = ?3 \
             WHERE owner = ?4 AND id = ?5",
        )
        .map_err(|e| Error::internal(e.to_string()))?
        .execute(params![
            sql_id(track_id),
            layer,
            start,
            sql_id(owner),
            sql_id(clip_id)
        ])
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    for &(clip_id, track_id, layer) in diff.clips_added.iter().chain(&diff.clips_modified) {
        let clip = new.clip(clip_id).ok_or_else(|| {
            Error::internal(format!(
                "diff named clip {clip_id} on {track_id} layer {layer}, but it is missing"
            ))
        })?;
        put_clip(tx, owner, (track_id, layer), clip, blob_hashes)?;
    }
    for &clip_id in &diff.clips_removed {
        tx.prepare_cached("DELETE FROM clips WHERE owner = ?1 AND id = ?2")
            .map_err(|e| Error::internal(e.to_string()))?
            .execute(params![sql_id(owner), sql_id(clip_id)])
            .map_err(|e| Error::internal(e.to_string()))?;
    }
    Ok(())
}

fn put_clip(
    tx: &Connection,
    owner: TimelineId,
    (track, layer): (TrackId, usize),
    clip: Timed<&Clip>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let data = encode_clip(tx, &clip, blob_hashes)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO clips \
         (owner, id, track_id, layer, start, duration, media_id, data) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        sql_id(owner),
        sql_id(clip.id),
        sql_id(track),
        layer,
        clip.start,
        clip.duration,
        clip.media().map(sql_id),
        data,
    ])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn upsert_subtitle_track(
    tx: &Connection,
    tl_id: TimelineId,
    ord: usize,
    sr: &SubtitleTrack,
) -> Result<()> {
    let row = SubtitleTrackRow::of(sr);
    let data = serde_json::to_string(&row).map_err(json_err)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO subtitles (tl_id, id, ord, data) VALUES (?1, ?2, ?3, ?4)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![sql_id(tl_id), sql_id(sr.id), ord as i64, data])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn sync_subtitles(
    tx: &Connection,
    tl_id: TimelineId,
    diff: Option<&vidcut_commands::project_diff::SheetDiff>,
    new: &Subtitles,
) -> Result<()> {
    let Some(diff) = diff else {
        for (ord, new_s) in new.iter().enumerate() {
            upsert_subtitle_track(tx, tl_id, ord, new_s)?;
            sync_cues(tx, tl_id, new_s.id, &new_s.cues)?;
        }
        return Ok(());
    };
    if !diff.subtitles_changed {
        return Ok(());
    }
    for &sub_id in &diff.subtitles_removed {
        tx.execute(
            "DELETE FROM cues WHERE tl_id = ?1 AND sub_id = ?2",
            params![sql_id(tl_id), sql_id(sub_id)],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute(
            "DELETE FROM subtitles WHERE tl_id = ?1 AND id = ?2",
            params![sql_id(tl_id), sql_id(sub_id)],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    for &(sub_id, ord) in diff
        .subtitles_added
        .iter()
        .chain(&diff.subtitles_meta_changed)
        .chain(&diff.subtitles_reordered)
    {
        let new_s = &new[ord];
        debug_assert_eq!(new_s.id, sub_id);
        upsert_subtitle_track(tx, tl_id, ord, new_s)?;
    }
    {
        let mut del = tx
            .prepare_cached("DELETE FROM cues WHERE tl_id = ?1 AND sub_id = ?2 AND id = ?3")
            .map_err(|e| Error::internal(e.to_string()))?;
        for &(sub_id, cue_id) in &diff.cues_removed {
            del.execute(params![sql_id(tl_id), sql_id(sub_id), sql_id(cue_id)])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    for &(sub_id, cue_id, ord) in &diff.cues_reordered {
        tx.prepare_cached("UPDATE cues SET ord = ?1 WHERE tl_id = ?2 AND sub_id = ?3 AND id = ?4")
            .map_err(|e| Error::internal(e.to_string()))?
            .execute(params![
                ord as i64,
                sql_id(tl_id),
                sql_id(sub_id),
                sql_id(cue_id)
            ])
            .map_err(|e| Error::internal(e.to_string()))?;
    }
    for &(sub_id, cue_id, ord) in diff.cues_added.iter().chain(&diff.cues_modified) {
        if let Some(s) = new.index_of(sub_id).map(|i| &new[i]) {
            let new_c = &s.cues[ord];
            debug_assert_eq!(new_c.id, cue_id);
            let data = serde_json::to_string(new_c).map_err(json_err)?;
            tx.prepare_cached(
                "INSERT OR REPLACE INTO cues \
                 (tl_id, sub_id, id, ord, start, duration, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|e| Error::internal(e.to_string()))?
            .execute(params![
                sql_id(tl_id),
                sql_id(sub_id),
                sql_id(new_c.id),
                ord as i64,
                new_c.start,
                new_c.duration,
                data,
            ])
            .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    Ok(())
}

fn sync_cues(
    tx: &Connection,
    tl_id: TimelineId,
    sub_id: SubtitleTrackId,
    new: &SharedVec<Cue>,
) -> Result<()> {
    let mut ins = tx
        .prepare_cached(
            "INSERT INTO cues (tl_id, sub_id, id, ord, start, duration, data) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (ord, new_c) in new.iter().enumerate() {
        let data = serde_json::to_string(new_c).map_err(json_err)?;
        ins.execute(params![
            sql_id(tl_id),
            sql_id(sub_id),
            sql_id(new_c.id),
            ord as i64,
            new_c.start,
            new_c.duration,
            data,
        ])
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    Ok(())
}

fn clip_has_heavy_blobs(clip: &Clip) -> bool {
    let Some(pic) = clip.picture.as_deref() else {
        return false;
    };
    if pic
        .stabilization
        .as_ref()
        .and_then(|s| s.made.as_ref())
        .is_some_and(|m| m.frames.len() >= BLOB_MIN_SAMPLES)
    {
        return true;
    }
    pic.composition.as_ref().is_some_and(|comp| {
        comp.nodes.iter().any(|n| match &n.tool {
            Tool::Tracker(t) => t.patterns.iter().any(|p| {
                p.path
                    .as_ref()
                    .is_some_and(|mp| mp.samples.len() >= BLOB_MIN_SAMPLES)
            }),
            _ => false,
        })
    })
}

fn cached_blob_hash(
    tx: &Connection,
    blob_hashes: Option<&BlobHashCache>,
    ptr: usize,
    matches: impl FnOnce(&BlobWeak) -> bool,
) -> Result<Option<String>> {
    let hit = blob_hashes.and_then(|cache| {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        let (weak, hash) = guard.get(&ptr)?;
        matches(weak).then(|| hash.clone())
    });
    let Some(hash) = hit else {
        return Ok(None);
    };
    let present: i64 = tx
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM blobs WHERE hash = ?1)")
        .map_err(|e| Error::internal(e.to_string()))?
        .query_row(params![&hash], |r| r.get(0))
        .map_err(|e| Error::internal(e.to_string()))?;
    Ok((present != 0).then_some(hash))
}

fn write_blob(tx: &Connection, raw: &[u8]) -> Result<String> {
    let hash = vidcut_project::fingerprint::digest(raw);
    let compressed = compress_bytes(raw)?;
    tx.prepare_cached("INSERT OR IGNORE INTO blobs (hash, data) VALUES (?1, ?2)")
        .map_err(|e| Error::internal(e.to_string()))?
        .execute(params![&hash, compressed])
        .map_err(|e| Error::internal(e.to_string()))?;
    Ok(hash)
}

fn store_arc_blob<T: Serialize>(
    tx: &Connection,
    arc: &Arc<Vec<T>>,
    blob_hashes: Option<&BlobHashCache>,
    matches: impl FnOnce(&BlobWeak) -> bool,
    wrap: impl FnOnce(Weak<Vec<T>>) -> BlobWeak,
) -> Result<String> {
    let ptr = Arc::as_ptr(arc) as usize;
    if let Some(hash) = cached_blob_hash(tx, blob_hashes, ptr, matches)? {
        return Ok(hash);
    }
    let raw = serde_json::to_vec(&**arc).map_err(json_err)?;
    let hash = write_blob(tx, &raw)?;
    if let Some(cache) = blob_hashes {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(ptr, (wrap(Arc::downgrade(arc)), hash.clone()));
    }
    Ok(hash)
}

fn store_samples_blob(
    tx: &Connection,
    samples: &Arc<Vec<PathSample>>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<String> {
    store_arc_blob(
        tx,
        samples,
        blob_hashes,
        |w| matches!(w, BlobWeak::Samples(weak) if weak.upgrade().is_some_and(|a| Arc::ptr_eq(&a, samples))),
        BlobWeak::Samples,
    )
}

fn store_frames_blob(
    tx: &Connection,
    frames: &Arc<Vec<[f32; 8]>>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<String> {
    store_arc_blob(
        tx,
        frames,
        blob_hashes,
        |w| matches!(w, BlobWeak::Frames(weak) if weak.upgrade().is_some_and(|a| Arc::ptr_eq(&a, frames))),
        BlobWeak::Frames,
    )
}

fn encode_clip(
    tx: &Connection,
    clip: &Clip,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<String> {
    if !clip_has_heavy_blobs(clip) {
        return serde_json::to_string(&without_id(clip)?).map_err(json_err);
    }
    let mut light = clip.clone();
    let mut stab_hash = None;
    let mut sample_hashes = Vec::new();
    if let Some(pic) = light.picture.as_deref_mut() {
        if let Some(made) = pic
            .stabilization
            .as_mut()
            .and_then(|s| s.made.as_mut())
            .filter(|m| m.frames.len() >= BLOB_MIN_SAMPLES)
        {
            stab_hash = Some(store_frames_blob(tx, &made.frames, blob_hashes)?);
            made.frames = Arc::new(Vec::new());
        }
        if let Some(comp) = pic.composition.as_mut() {
            for (ni, node) in comp.nodes.iter_mut().enumerate() {
                let Tool::Tracker(tracker) = &mut node.tool else {
                    continue;
                };
                for (pi, pat) in tracker.patterns.iter_mut().enumerate() {
                    if let Some(mp) = pat
                        .path
                        .as_mut()
                        .filter(|mp| mp.samples.len() >= BLOB_MIN_SAMPLES)
                    {
                        let hash = store_samples_blob(tx, &mp.samples, blob_hashes)?;
                        sample_hashes.push((ni, pi, hash));
                        mp.samples = Arc::new(Vec::new());
                    }
                }
            }
        }
    }
    let mut val = without_id(&light)?;
    if let Some(pic) = val.get_mut("picture").and_then(Value::as_object_mut) {
        if let Some(hash) = stab_hash
            && let Some(frames) = pic
                .get_mut("stabilization")
                .and_then(Value::as_object_mut)
                .and_then(|s| s.get_mut("made"))
                .and_then(Value::as_object_mut)
                .and_then(|m| m.get_mut("frames"))
        {
            *frames = json!({ "$blob": hash });
        }
        if !sample_hashes.is_empty()
            && let Some(nodes) = pic
                .get_mut("composition")
                .and_then(Value::as_object_mut)
                .and_then(|c| c.get_mut("nodes"))
                .and_then(Value::as_array_mut)
        {
            for (ni, pi, hash) in sample_hashes {
                if let Some(samples) = nodes
                    .get_mut(ni)
                    .and_then(|n| n.get_mut("patterns"))
                    .and_then(Value::as_array_mut)
                    .and_then(|pats| pats.get_mut(pi))
                    .and_then(|p| p.get_mut("path"))
                    .and_then(Value::as_object_mut)
                    .and_then(|mp| mp.get_mut("samples"))
                {
                    *samples = json!({ "$blob": hash });
                }
            }
        }
    }
    serde_json::to_string(&val).map_err(json_err)
}

fn take_blob_ref(slot: &mut Value) -> Option<String> {
    let hash = slot
        .as_object()
        .filter(|map| map.len() == 1)
        .and_then(|map| map.get("$blob"))
        .and_then(Value::as_str)
        .map(String::from)?;
    *slot = Value::Array(Vec::new());
    Some(hash)
}

fn load_arc_blob<T: DeserializeOwned>(
    conn: &Connection,
    path: &Path,
    hash: &str,
    cache: &mut HashMap<String, Arc<Vec<T>>>,
    blob_hashes: Option<&BlobHashCache>,
    wrap: impl FnOnce(Weak<Vec<T>>) -> BlobWeak,
) -> Result<Arc<Vec<T>>> {
    if let Some(hit) = cache.get(hash) {
        return Ok(Arc::clone(hit));
    }
    let compressed: Vec<u8> = conn
        .prepare_cached("SELECT data FROM blobs WHERE hash = ?1")
        .map_err(|e| sqlite_err(path, e))?
        .query_row(params![hash], |r| r.get(0))
        .map_err(|e| Error::invalid(format!("{} missing blob {hash}: {e}", path.display())))?;
    let raw = decompress_bytes(&compressed)?;
    let items: Vec<T> = serde_json::from_slice(&raw)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;
    let arc = Arc::new(items);
    cache.insert(hash.to_string(), Arc::clone(&arc));
    if let Some(hashes) = blob_hashes {
        let mut guard = hashes.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            Arc::as_ptr(&arc) as usize,
            (wrap(Arc::downgrade(&arc)), hash.to_string()),
        );
    }
    Ok(arc)
}

fn without_id(clip: &Clip) -> Result<Value> {
    let mut val = serde_json::to_value(clip).map_err(json_err)?;
    if let Some(fields) = val.as_object_mut() {
        fields.remove("id");
    }
    Ok(val)
}

fn decode_clip(
    conn: &Connection,
    path: &Path,
    (id, raw): (ClipId, &str),
    frame_cache: &mut HashMap<String, Arc<Vec<[f32; 8]>>>,
    sample_cache: &mut HashMap<String, Arc<Vec<PathSample>>>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<Clip> {
    let mut val: Value = serde_json::from_str(raw)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;
    if let Some(fields) = val.as_object_mut() {
        fields.insert("id".into(), Value::from(id.to_string()));
    }
    let mut stab_hash = None;
    let mut sample_hashes = Vec::new();
    if let Some(pic) = val.get_mut("picture").and_then(Value::as_object_mut) {
        if let Some(frames) = pic
            .get_mut("stabilization")
            .and_then(Value::as_object_mut)
            .and_then(|s| s.get_mut("made"))
            .and_then(Value::as_object_mut)
            .and_then(|m| m.get_mut("frames"))
            && let Some(hash) = take_blob_ref(frames)
        {
            stab_hash = Some(hash);
        }
        if let Some(nodes) = pic
            .get_mut("composition")
            .and_then(Value::as_object_mut)
            .and_then(|c| c.get_mut("nodes"))
            .and_then(Value::as_array_mut)
        {
            for (ni, node) in nodes.iter_mut().enumerate() {
                let Some(patterns) = node.get_mut("patterns").and_then(Value::as_array_mut) else {
                    continue;
                };
                for (pi, pat) in patterns.iter_mut().enumerate() {
                    if let Some(samples) = pat
                        .get_mut("path")
                        .and_then(Value::as_object_mut)
                        .and_then(|p| p.get_mut("samples"))
                        && let Some(hash) = take_blob_ref(samples)
                    {
                        sample_hashes.push((ni, pi, hash));
                    }
                }
            }
        }
    }
    let mut clip: Clip = serde_json::from_value(val)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;
    if let Some(pic) = clip.picture.as_deref_mut() {
        if let Some(hash) = stab_hash {
            let arc = load_arc_blob(
                conn,
                path,
                &hash,
                frame_cache,
                blob_hashes,
                BlobWeak::Frames,
            )?;
            if let Some(made) = pic.stabilization.as_mut().and_then(|s| s.made.as_mut()) {
                made.frames = arc;
            }
        }
        if !sample_hashes.is_empty()
            && let Some(comp) = pic.composition.as_mut()
        {
            for (ni, pi, hash) in sample_hashes {
                let arc = load_arc_blob(
                    conn,
                    path,
                    &hash,
                    sample_cache,
                    blob_hashes,
                    BlobWeak::Samples,
                )?;
                if let Some(node) = comp.nodes.get_mut(ni)
                    && let Tool::Tracker(tracker) = &mut node.tool
                    && let Some(pat) = tracker.patterns.get_mut(pi)
                    && let Some(mp) = pat.path.as_mut()
                {
                    mp.samples = arc;
                }
            }
        }
    }
    Ok(clip)
}

fn collect_blob_refs(val: &Value, used: &mut HashSet<String>) {
    match val {
        Value::Array(items) => {
            for item in items {
                collect_blob_refs(item, used);
            }
        }
        Value::Object(map) => {
            if map.len() == 1
                && let Some(hash) = map.get("$blob").and_then(Value::as_str)
            {
                used.insert(hash.to_string());
                return;
            }
            for child in map.values() {
                collect_blob_refs(child, used);
            }
        }
        _ => {}
    }
}

pub(crate) fn gc_blobs(tx: &Connection) -> Result<()> {
    let mut used = HashSet::new();
    {
        let mut stmt = tx
            .prepare_cached("SELECT data FROM clips WHERE instr(data, '\"$blob\"') > 0")
            .map_err(|e| Error::internal(e.to_string()))?;
        let mut rows = stmt.query([]).map_err(|e| Error::internal(e.to_string()))?;
        while let Some(r) = rows.next().map_err(|e| Error::internal(e.to_string()))? {
            let raw: String = r.get(0).map_err(|e| Error::internal(e.to_string()))?;
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                collect_blob_refs(&val, &mut used);
            }
        }
    }
    let hashes: Vec<String> = {
        let mut stmt = tx
            .prepare_cached("SELECT hash FROM blobs")
            .map_err(|e| Error::internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| Error::internal(e.to_string()))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| Error::internal(e.to_string()))?
    };
    let mut del = tx
        .prepare_cached("DELETE FROM blobs WHERE hash = ?1")
        .map_err(|e| Error::internal(e.to_string()))?;
    for h in hashes {
        if !used.contains(&h) {
            del.execute(params![h])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    Ok(())
}

fn relativize_path(path: &mut PathBuf, dir: &Path) {
    if let Ok(rel) = path.strip_prefix(dir) {
        *path = portable(rel);
    }
}

fn relativize_path_str(s: &mut String, dir: &Path) {
    let mut path = PathBuf::from(&*s);
    relativize_path(&mut path, dir);
    *s = path.to_string_lossy().into_owned();
}

fn resolve_path(file: &mut PathBuf, dir: &Path) {
    if !absolute_anywhere(file) {
        *file = dir.join(native(file));
    }
}

fn resolve_path_str(s: &mut String, dir: &Path) {
    let mut path = PathBuf::from(&*s);
    resolve_path(&mut path, dir);
    *s = path.to_string_lossy().into_owned();
}

fn map_media_value(v: &mut Value, map: &impl Fn(&mut String)) {
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    for key in ["path", "input_lut"] {
        if let Some(Value::String(s)) = obj.get_mut(key) {
            map(s);
        }
    }
}

fn map_lut_value(v: &mut Value, map: &impl Fn(&mut String)) {
    if let Some(obj) = v.as_object_mut()
        && let Some(Value::String(s)) = obj.get_mut("file")
    {
        map(s);
    }
}

fn map_settings_value(v: &mut Value, map: &impl Fn(&mut String)) {
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    for key in ["input_lut", "output_lut", "video_monitor_lut"] {
        if let Some(Value::String(s)) = obj.get_mut(key) {
            map(s);
        }
    }
    for key in ["color_viewer_lut", "scopes_lut"] {
        if let Some(lut) = obj.get_mut(key) {
            map_lut_value(lut, map);
        }
    }
}

fn map_set_str(c: &mut Change, map: &impl Fn(&mut String)) {
    if let Change::Set { before, after } = c {
        for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
            if let Value::String(s) = slot {
                map(s);
            }
        }
    }
}

fn map_lut_change(c: &mut Change, map: &impl Fn(&mut String)) {
    match c {
        Change::Set { before, after } => {
            for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
                map_lut_value(slot, map);
            }
        }
        Change::Fields(fields) => {
            if let Some(file) = fields.get_mut("file") {
                map_set_str(file, map);
            }
        }
        Change::Items(_) => {}
    }
}

fn map_settings_change(c: &mut Change, map: &impl Fn(&mut String)) {
    match c {
        Change::Set { before, after } => {
            for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
                map_settings_value(slot, map);
            }
        }
        Change::Fields(fields) => {
            for key in ["input_lut", "output_lut", "video_monitor_lut"] {
                if let Some(field) = fields.get_mut(key) {
                    map_set_str(field, map);
                }
            }
            for key in ["color_viewer_lut", "scopes_lut"] {
                if let Some(lut) = fields.get_mut(key) {
                    map_lut_change(lut, map);
                }
            }
        }
        Change::Items(_) => {}
    }
}

fn map_media_change(c: &mut Change, map: &impl Fn(&mut String)) {
    match c {
        Change::Set { before, after } => {
            for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
                map_media_value(slot, map);
            }
        }
        Change::Fields(fields) => {
            for key in ["path", "input_lut"] {
                if let Some(field) = fields.get_mut(key) {
                    map_set_str(field, map);
                }
            }
        }
        Change::Items(_) => {}
    }
}

fn map_media_list_change(c: &mut Change, map: &impl Fn(&mut String)) {
    match c {
        Change::Set { before, after } => {
            for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
                if let Some(items) = slot.as_array_mut() {
                    for item in items {
                        map_media_value(item, map);
                    }
                }
            }
        }
        Change::Items(items) => {
            items.map_items(|v| map_media_value(v, map), |c| map_media_change(c, map));
        }
        Change::Fields(_) => {}
    }
}

fn map_change(change: &mut Change, map: &impl Fn(&mut String)) {
    match change {
        Change::Set { before, after } => {
            for slot in [before.as_mut(), after.as_mut()].into_iter().flatten() {
                let Some(obj) = slot.as_object_mut() else {
                    continue;
                };
                if let Some(Value::Array(items)) = obj.get_mut("media") {
                    for item in items {
                        map_media_value(item, map);
                    }
                }
                if let Some(settings) = obj.get_mut("settings") {
                    map_settings_value(settings, map);
                }
            }
        }
        Change::Fields(fields) => {
            if let Some(media) = fields.get_mut("media") {
                map_media_list_change(media, map);
            }
            if let Some(settings) = fields.get_mut("settings") {
                map_settings_change(settings, map);
            }
        }
        Change::Items(_) => {}
    }
}

pub(crate) fn relativize_project(project: &mut Project, dir: &Path) {
    relativize_settings(&mut project.settings, dir);
    for m in project.media.iter_mut() {
        relativize_media(m, dir);
    }
}

pub(crate) fn relativize_change(change: &mut Change, dir: &Path) {
    map_change(change, &|s| relativize_path_str(s, dir));
}

pub(crate) fn resolve_change(change: &mut Change, dir: &Path) {
    map_change(change, &|s| resolve_path_str(s, dir));
}

fn relativize_media(m: &mut Media, dir: &Path) {
    relativize_path(&mut m.path, dir);
    if let Some(lut) = m.input_lut.as_mut() {
        relativize_path(lut, dir);
    }
}

fn relativize_settings(settings: &mut Settings, dir: &Path) {
    if let Some(p) = settings.input_lut.as_mut() {
        relativize_path(p, dir);
    }
    if let Some(p) = settings.output_lut.as_mut() {
        relativize_path(p, dir);
    }
    if let Some(p) = settings.video_monitor_lut.as_mut() {
        relativize_path(p, dir);
    }
    for lut in [&mut settings.color_viewer_lut, &mut settings.scopes_lut] {
        if let vidcut_project::model::MonitorLut::File(path) = lut {
            relativize_path(path, dir);
        }
    }
}

pub(crate) fn resolve_paths(project: &mut Project, dir: &Path) {
    let Project {
        media, settings, ..
    } = project;
    for m in media.iter_mut() {
        resolve_path(&mut m.path, dir);
        if let Some(lut) = m.input_lut.as_mut() {
            resolve_path(lut, dir);
        }
    }
    if let Some(p) = settings.input_lut.as_mut() {
        resolve_path(p, dir);
    }
    if let Some(p) = settings.output_lut.as_mut() {
        resolve_path(p, dir);
    }
    if let Some(p) = settings.video_monitor_lut.as_mut() {
        resolve_path(p, dir);
    }
    for lut in [&mut settings.color_viewer_lut, &mut settings.scopes_lut] {
        if let vidcut_project::model::MonitorLut::File(path) = lut {
            resolve_path(path, dir);
        }
    }
}

fn portable(relative: &Path) -> PathBuf {
    #[cfg(windows)]
    let path = PathBuf::from(relative.to_string_lossy().replace('\\', "/"));
    #[cfg(not(windows))]
    let path = relative.to_path_buf();
    path
}

fn native(relative: &Path) -> PathBuf {
    #[cfg(windows)]
    let path = PathBuf::from(relative.to_string_lossy().replace('/', "\\"));
    #[cfg(not(windows))]
    let path = relative.to_path_buf();
    path
}

fn absolute_anywhere(path: &Path) -> bool {
    let Some(s) = path.to_str() else {
        return path.is_absolute();
    };
    s.starts_with(['/', '\\']) || windows_absolute(s)
}

#[cfg(test)]
pub(crate) use self::tests::{editor_from_loaded, load_editor, save_editor, transact_editor};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::test_support::FakeEnv;
    use vidcut_commands::Envelope;
    use vidcut_edit::editor::Editor;
    use vidcut_project::model::{
        ClipCache, ClipId, ClipRetime, Composition, MotionPath, Node, PathSample, Pattern, Picture,
        Settings, Stabilization, Stabilized, Stabilizing, Tracker,
    };

    pub(crate) fn editor_from_loaded(loaded: Loaded) -> Editor {
        if loaded.meta.external_dirty
            && let Some(mut last) = loaded.external_prev
        {
            for job in &mut last.queue {
                if let Some(now) = loaded.project.queue.iter().find(|j| j.id == job.id) {
                    job.status.clone_from(&now.status);
                }
            }
            vidcut_edit::ops::clip_filter::copy_rendered(&loaded.project, &mut last);
            let mut editor = Editor::on_db(last, loaded.history, &loaded.meta);
            editor.record_external(loaded.project, vidcut_system::time::now_ms());
            return editor;
        }
        Editor::on_db(loaded.project, loaded.history, &loaded.meta)
    }

    pub(crate) fn load_editor(store: &Store) -> Result<Editor> {
        let loaded = store.load()?;
        vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
        Ok(editor_from_loaded(loaded))
    }

    pub(crate) fn load_project_editor(store: &Store) -> Result<Editor> {
        let loaded = store.load_project()?;
        vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
        Ok(editor_from_loaded(loaded))
    }

    pub(crate) fn transact_editor<T>(
        store: &Store,
        f: impl FnOnce(&mut Editor) -> Result<T>,
    ) -> Result<T> {
        store.transact(|loaded| {
            vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
            let mut ed = editor_from_loaded(loaded);
            let was = ed.unsaved();
            let out = f(&mut ed)?;
            if ed.unsaved() == was {
                return Ok((out, None));
            }
            let commit = Commit {
                slices: ed.take_writes(),
            };
            Ok((out, Some(commit)))
        })
    }

    pub(crate) fn save_editor(store: &Store, ed: &mut Editor) -> Result<()> {
        let slices = ed.take_writes();
        let moves: usize = slices.iter().map(|s| s.moves.len()).sum();
        let (meta, added) = store.save(&Commit { slices })?;
        ed.saved(moves, &meta, added);
        Ok(())
    }

    fn project_in(dir: &Path) -> Store {
        let path = dir.join("p.vidcut");
        let project = Project::new(Settings {
            auto_format: false,
            ..Settings::default()
        });
        Store::create(&path, &project).unwrap()
    }

    fn add_bin(store: &Store, name: &str) {
        let request = json!({"method": "bins.add", "params": {"path": name}});
        transact_editor(store, |ed| {
            ed.apply(
                Envelope::from_json(request).unwrap(),
                &FakeEnv::default().settings(),
                None,
                0,
                |_| Ok(()),
            )
        })
        .unwrap();
    }

    fn external_flip_ripple(path: &Path) {
        let conn = open_conn(path).unwrap();
        let data: String = conn
            .query_row("SELECT data FROM meta WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        let swapped = data.replace("\"ripple_on\":true", "\"ripple_on\":false");
        conn.execute("UPDATE meta SET data = ?1 WHERE id = 1", params![swapped])
            .unwrap();
    }

    fn motion_clip(
        id: ClipId,
        media: MediaId,
        start: i64,
        samples: Vec<PathSample>,
    ) -> vidcut_project::model::Timed {
        vidcut_project::model::Timed {
            start,
            clip: Clip {
                id,
                source: vidcut_project::model::ClipSource::Media(media),
                duration: 20,
                source_in: 0,
                phase: 0.0,
                video: true,
                audio: None,
                enabled: true,
                name: None,
                effects: None,
                picture: Some(
                    Picture {
                        composition: Some(Composition {
                            nodes: vec![Node {
                                name: "Tracker1".into(),
                                tool: Tool::Tracker(Tracker {
                                    patterns: vec![Pattern {
                                        name: "Pattern 1".into(),
                                        enabled: true,
                                        path: Some(MotionPath {
                                            subject: None,
                                            tracked: true,
                                            samples: Arc::new(samples),
                                            tracks: Vec::new(),
                                            bends: Vec::new(),
                                        }),
                                        center: None,
                                        width: None,
                                        height: None,
                                        offset: None,
                                        kind: None,
                                        search_width: None,
                                        search_height: None,
                                        channel: None,
                                        select_time: None,
                                        placed: false,
                                        tracked_center: None,
                                        keys: Vec::new(),
                                    }],
                                    operation: None,
                                    merge: None,
                                    edges: None,
                                    filter_method: None,
                                    window_method: None,
                                    apply_mode: None,
                                    operator: None,
                                    subtractive_additive: None,
                                    flatten_transform: false,
                                    match_position: true,
                                    match_rotation: true,
                                    match_scaling: true,
                                    mapping_type: None,
                                    corners: None,
                                    pivot_type: None,
                                    pivot_tracker: None,
                                    pivot: None,
                                    reference_time: None,
                                    custom_time: None,
                                    intermediate_points: None,
                                    fade_frames: None,
                                    adaptive_mode: None,
                                    match_tolerance: None,
                                    path_center: None,
                                    find: None,
                                    made: None,
                                }),
                                input: None,
                                foreground: None,
                                effect_mask: None,
                                detail_map: None,
                                brightness_map: None,
                                color_images: Default::default(),
                                pass_through: false,
                                locked: false,
                                blend: None,
                                blur_alpha: true,
                                pre_divide_post_multiply: true,
                                multiply_by_mask: false,
                                mask_channel: None,
                                mask_range: None,
                                mask_clip: None,
                                place: [0.0, 0.0],
                                keys: Vec::new(),
                                connect: None,
                                connect_numbers: Vec::new(),
                            }],
                            loop_play: true,
                            ping_pong: false,
                            start: 0,
                        }),
                        ..Picture::default()
                    }
                    .into(),
                ),
                speed: None,
                retime: ClipRetime::Project,
                color: None,
                render_cache: ClipCache::Auto,
                link: None,
                linked_at: None,
                color_group: None,
                versions: None,
                takes: None,
                camera_raw: None,
                rendered: false,
                grade_modified: None,
                sound_channels: Vec::new(),
                markers: Vec::new(),
            },
        }
    }

    fn sample_path() -> Vec<PathSample> {
        (0..20)
            .map(|frame| PathSample {
                frame,
                center: [0.5, 0.5],
                size: [0.1, 0.1],
                rotation: 0.0,
            })
            .collect()
    }

    #[test]
    fn a_saved_project_keeps_its_paths_absolute() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = vidcut_system::dirs::canonical(tmp.path()).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut project = fixture.editor.project().clone();
        let m1 = project.media.iter().next().unwrap().id;
        project.media.get_mut(m1).unwrap().path = dir.join("1.mp4");
        let path = dir.join("p.vidcut");
        let store = Store::create(&path, &project).unwrap();
        let mut editor = load_editor(&store).unwrap();
        save_editor(&store, &mut editor).unwrap();
        assert_eq!(editor.project().media(m1).unwrap().path, dir.join("1.mp4"));
    }

    #[test]
    fn a_save_adds_events_to_the_history() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        add_bin(&store, "a");
        let before = store.history_db().meta().unwrap().steps;
        add_bin(&store, "b");
        let after = store.history_db().meta().unwrap().steps;
        assert_eq!((before, after), (1, 2));
    }

    #[test]
    fn an_outside_edit_is_one_undo_step() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        add_bin(&store, "a");
        external_flip_ripple(store.path());
        let newest = load_editor(&store).unwrap().history_view(1).unwrap().0;
        assert_eq!(newest[0].step.label, vidcut_commands::history::EXTERNAL);
    }

    #[test]
    fn a_dry_run_after_an_outside_change_leaves_the_project_file_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        add_bin(&store, "a");
        external_flip_ripple(store.path());
        let request = json!({"method": "bins.add", "params": {"path": "b"}, "dry_run": true});
        transact_editor(&store, |ed| {
            ed.apply(
                Envelope::from_json(request).unwrap(),
                &FakeEnv::default().settings(),
                None,
                0,
                |_| Ok(()),
            )
        })
        .unwrap();
        assert!(store.history_db().meta().unwrap().external_dirty);
        assert!(
            !load_project_editor(&store)
                .unwrap()
                .project()
                .settings
                .ripple_on
        );
    }

    #[test]
    fn a_non_sqlite_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        std::fs::write(&path, "{}").unwrap();
        let err = Store::open(&path).unwrap().load().err().unwrap();
        assert_eq!(err.code, vidcut_base::error::ErrorCode::InvalidEdit);
    }

    #[test]
    fn identical_motion_paths_share_one_blob_row() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let samples = sample_path();
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        let (c1, c2) = (proj.alloc_clip_id(), proj.alloc_clip_id());
        proj.tracks_mut(&proj.open_sheet())
            .clips_mut(0)
            .replace(vec![
                motion_clip(c1, m1, 0, samples.clone()),
                motion_clip(c2, m1, 20, samples),
            ]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let (count, row_data): (i64, String) = store
            .with_conn(|c| {
                let count = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let data = c
                    .query_row("SELECT data FROM clips WHERE id = 1", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok((count, data))
            })
            .unwrap();
        assert_eq!(count, 1);
        assert!(row_data.contains("\"$blob\""));
    }

    #[test]
    fn saving_one_changed_clip_leaves_other_clip_rows_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let samples = sample_path();
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        let (c1, c2) = (proj.alloc_clip_id(), proj.alloc_clip_id());
        proj.tracks_mut(&proj.open_sheet())
            .clips_mut(0)
            .replace(vec![
                motion_clip(c1, m1, 0, samples.clone()),
                motion_clip(c2, m1, 20, samples),
            ]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let mut ed = load_editor(&store).unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    "CREATE TEMP TABLE written (id INTEGER);
                     CREATE TEMP TRIGGER tr_clip_ins AFTER INSERT ON clips
                     BEGIN INSERT INTO written VALUES (NEW.id); END;
                     CREATE TEMP TRIGGER tr_clip_upd AFTER UPDATE ON clips
                     BEGIN INSERT INTO written VALUES (NEW.id); END;",
                )
                .map_err(|e| sqlite_err(&path, e))?;
                Ok(())
            })
            .unwrap();
        let req = Envelope::from_json(
            json!({"method": "clip.set", "params": {"clips": "c1", "color": "teal"}}),
        )
        .unwrap();
        ed.apply(req, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        save_editor(&store, &mut ed).unwrap();
        let written: Vec<i64> = store
            .with_conn(|c| {
                let mut stmt = c
                    .prepare("SELECT id FROM written")
                    .map_err(|e| sqlite_err(&path, e))?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, i64>(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        assert_eq!(written, vec![1]);
    }

    #[test]
    fn moving_a_project_file_keeps_its_history_and_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let a = vidcut_system::dirs::canonical(dir.path())
            .unwrap()
            .join("a");
        let b = vidcut_system::dirs::canonical(dir.path())
            .unwrap()
            .join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        proj.media.get_mut(m1).unwrap().path = a.join("clip.mp4");
        let path_a = a.join("p.vidcut");
        let store = Store::create(&path_a, &proj).unwrap();
        add_bin(&store, "scenes");
        store.close();
        drop(store);
        let path_b = b.join("p.vidcut");
        std::fs::rename(&path_a, &path_b).unwrap();
        let moved = load_editor(&Store::open(&path_b).unwrap()).unwrap();
        assert_eq!(
            (
                moved.project().media(m1).unwrap().path.clone(),
                moved.project().bins.clone(),
                moved.history_counts()
            ),
            (b.join("clip.mp4"), vec!["scenes".into()], (1, 0))
        );
    }

    #[test]
    fn gc_blobs_removes_unreferenced_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        let c1 = proj.alloc_clip_id();
        proj.tracks_mut(&proj.open_sheet())
            .clips_mut(0)
            .replace(vec![motion_clip(c1, m1, 0, sample_path())]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        transact_editor(&store, |ed| {
            ed.apply(
                Envelope::from_json(json!({"method": "edit.delete", "params": {"clips": "c1"}}))
                    .unwrap(),
                &FakeEnv::default().settings(),
                None,
                0,
                |_| Ok(()),
            )
        })
        .unwrap();
        let count_after_gc: i64 = store
            .with_conn(|c| {
                let tx = c.transaction().unwrap();
                gc_blobs(&tx).unwrap();
                tx.commit().unwrap();
                c.query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        assert_eq!(count_after_gc, 0);
    }

    #[test]
    fn two_stores_keep_both_transact_edits() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        let s1 = store.clone();
        let s2 = store.clone();
        add_bin(&s1, "one");
        add_bin(&s2, "two");
        let loaded = load_editor(&store).unwrap();
        assert_eq!(
            (loaded.project().bins.clone(), loaded.history_counts()),
            (vec!["one".into(), "two".into()], (2, 0))
        );
    }

    #[test]
    fn saving_a_clip_reinserts_its_blob_when_missing_from_db() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        let c1 = proj.alloc_clip_id();
        proj.tracks_mut(&proj.open_sheet())
            .clips_mut(0)
            .replace(vec![motion_clip(c1, m1, 0, sample_path())]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let mut ed = load_editor(&store).unwrap();
        store
            .with_conn(|c| {
                c.execute("DELETE FROM blobs", [])
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok(())
            })
            .unwrap();
        let rename = Envelope::from_json(
            json!({"method": "clip.set", "params": {"clips": ["c1"], "name": "renamed"}}),
        )
        .unwrap();
        ed.apply(rename, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        save_editor(&store, &mut ed).unwrap();
        let blobs: i64 = store
            .with_conn(|c| {
                c.query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        let reloaded = load_editor(&store).unwrap();
        let comp = reloaded
            .project()
            .tracks(&reloaded.project().open_sheet())
            .at(0)
            .clips
            .at(0)
            .clip
            .picture
            .as_deref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::Tracker(tracker) = &comp.nodes[0].tool else {
            panic!("expected tracker");
        };
        let samples = &tracker.patterns[0].path.as_ref().unwrap().samples;
        assert_eq!((blobs, samples.len(), samples[0].frame), (1, 20, 0));
    }

    #[test]
    fn save_after_generation_bump_keeps_history_and_appends_edit() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        add_bin(&store, "a");
        add_bin(&store, "b");
        let mut ed = load_editor(&store).unwrap();
        store
            .with_conn(|c| {
                c.execute("UPDATE history_meta SET generation = 2 WHERE id = 1", [])
                    .map_err(|e| sqlite_err(store.path(), e))?;
                Ok(())
            })
            .unwrap();
        let add_c =
            Envelope::from_json(json!({"method": "bins.add", "params": {"path": "c"}})).unwrap();
        ed.apply(add_c, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        save_editor(&store, &mut ed).unwrap();
        let loaded = load_editor(&store).unwrap();
        assert_eq!(
            (loaded.history_counts(), loaded.project().bins.clone()),
            ((3, 0), vec!["a".into(), "b".into(), "c".into()])
        );
    }

    #[test]
    fn external_edit_after_moving_folder_has_no_spurious_path_diff() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_system::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir_all(&a).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        proj.media.get_mut(m1).unwrap().path = a.join("clip.mp4");
        let path_a = a.join("p.vidcut");
        let store = Store::create(&path_a, &proj).unwrap();
        store.close();
        drop(store);
        std::fs::rename(&a, &b).unwrap();
        let path_b = b.join("p.vidcut");
        external_flip_ripple(&path_b);
        let mut moved = load_editor(&Store::open(&path_b).unwrap()).unwrap();
        let undo =
            Envelope::from_json(json!({"method": "history.undo", "params": {"steps": 1}})).unwrap();
        moved
            .apply(undo, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        assert_eq!(
            (
                moved.project().settings.ripple_on,
                moved.project().media(m1).unwrap().path.clone()
            ),
            (true, b.join("clip.mp4"))
        );
    }

    #[test]
    fn undoing_media_relink_after_moving_folder_uses_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_system::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir_all(&a).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        proj.media.get_mut(m1).unwrap().path = a.join("clip.mp4");
        let path_a = a.join("p.vidcut");
        let store = Store::create(&path_a, &proj).unwrap();
        let mut env = FakeEnv::default();
        env.files.insert(
            a.join("sub").join("clip.mp4"),
            crate::test_support::media_info(
                4.0,
                vidcut_project::time::Rational::new(25, 1).unwrap(),
                true,
            ),
        );
        let relink = Envelope::from_json(json!({
            "method": "media.relink",
            "params": {
                "media": "m1",
                "path": a.join("sub").join("clip.mp4").to_string_lossy()
            }
        }))
        .unwrap();
        transact_editor(&store, |ed| env.apply_with_env(ed, relink, None)).unwrap();
        store.close();
        drop(store);
        std::fs::rename(&a, &b).unwrap();
        let mut moved = load_editor(&Store::open(&b.join("p.vidcut")).unwrap()).unwrap();
        let undo =
            Envelope::from_json(json!({"method": "history.undo", "params": {"steps": 1}})).unwrap();
        moved
            .apply(undo, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        assert_eq!(moved.project().media(m1).unwrap().path, b.join("clip.mp4"));
    }

    #[test]
    fn lut_paths_in_change_relativize_and_resolve_across_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_system::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        let mut c: Change = serde_json::from_value(json!({
            "fields": {
                "settings": {
                    "fields": {
                        "input_lut": {"set": {
                            "was": a.join("luts").join("base.cube").to_string_lossy(),
                            "is": a.join("luts").join("next.cube").to_string_lossy()
                        }},
                        "color_viewer_lut": {"set": {"was": "none", "is": {
                            "file": a.join("luts").join("view.cube").to_string_lossy()
                        }}}
                    }
                },
                "media": {
                    "items": {
                        "changed": {
                            "m1": {
                                "fields": {
                                    "input_lut": {"set": {
                                        "is": a.join("luts").join("clip.cube").to_string_lossy()
                                    }}
                                }
                            }
                        }
                    }
                }
            }
        }))
        .unwrap();
        relativize_change(&mut c, &a);
        let rel = serde_json::to_value(&c).unwrap();
        assert_eq!(
            (
                rel["fields"]["settings"]["fields"]["input_lut"]["set"]["was"].as_str(),
                rel["fields"]["settings"]["fields"]["color_viewer_lut"]["set"]["is"]["file"]
                    .as_str(),
                rel["fields"]["media"]["items"]["changed"]["m1"]["fields"]["input_lut"]["set"]
                    ["is"]
                    .as_str(),
            ),
            (
                Some("luts/base.cube"),
                Some("luts/view.cube"),
                Some("luts/clip.cube"),
            )
        );
        resolve_change(&mut c, &b);
        let res = serde_json::to_value(&c).unwrap();
        assert_eq!(
            (
                res["fields"]["settings"]["fields"]["input_lut"]["set"]["was"].as_str(),
                res["fields"]["settings"]["fields"]["color_viewer_lut"]["set"]["is"]["file"]
                    .as_str(),
                res["fields"]["media"]["items"]["changed"]["m1"]["fields"]["input_lut"]["set"]
                    ["is"]
                    .as_str(),
            ),
            (
                Some(b.join("luts").join("base.cube").to_string_lossy().as_ref()),
                Some(b.join("luts").join("view.cube").to_string_lossy().as_ref()),
                Some(b.join("luts").join("clip.cube").to_string_lossy().as_ref()),
            )
        );
    }

    #[test]
    fn stabilized_frames_offload_to_blobs_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let m1 = proj.media.iter().next().unwrap().id;
        let c1 = proj.alloc_clip_id();
        let mut clip = motion_clip(c1, m1, 0, Vec::new());
        clip.duration = 24;
        clip.picture = Some(
            Picture {
                stabilization: Some(Stabilization {
                    values: Stabilizing::default(),
                    off: false,
                    made: Some(Stabilized {
                        with: Stabilizing::default(),
                        first: 0,
                        frames: Arc::new(vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]; 24]),
                    }),
                }),
                ..Picture::default()
            }
            .into(),
        );
        proj.tracks_mut(&proj.open_sheet())
            .clips_mut(0)
            .replace(vec![clip]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let (blobs, raw_clip): (i64, String) = store
            .with_conn(|c| {
                let blobs = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let raw = c
                    .query_row("SELECT data FROM clips WHERE id = 1", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok((blobs, raw))
            })
            .unwrap();
        let loaded = load_editor(&store).unwrap();
        let frames = &loaded
            .project()
            .tracks(&loaded.project().open_sheet())
            .at(0)
            .clips
            .at(0)
            .clip
            .picture
            .as_deref()
            .unwrap()
            .stabilization
            .as_ref()
            .unwrap()
            .made
            .as_ref()
            .unwrap()
            .frames;
        assert_eq!(
            (blobs, raw_clip.contains("\"$blob\""), frames.len()),
            (1, true, 24)
        );
        assert_eq!(frames[0], [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn remote_journal_mode_uses_delete_without_wal_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let project = Project::new(Settings {
            auto_format: false,
            ..Settings::default()
        });
        let store = Store::create(&path, &project).unwrap();
        store
            .with_conn(|conn| {
                configure_journal(conn, true, true).map_err(|e| sqlite_err(&path, e))?;
                let mode: String = conn
                    .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let sync_mode: i64 = conn
                    .query_row("PRAGMA synchronous", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                assert_eq!(
                    (mode.to_ascii_lowercase().as_str(), sync_mode),
                    ("delete", 2)
                );
                Ok(())
            })
            .unwrap();
        add_bin(&store, "remote-bin");
        assert!(!sidecar(&path, "-wal").exists());
        assert_eq!(
            load_editor(&store).unwrap().project().bins,
            vec!["remote-bin"]
        );
    }

    #[test]
    fn registers_persist_without_marking_external_dirty_and_reset_on_replace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let project = Project::new(Settings::default());
        let store = Store::create(&path, &project).unwrap();
        let reg = vidcut_commands::registers::Register {
            name: "Color Pass".into(),
            clips: Vec::new(),
            fps: Settings::default().fps,
            attributes: vec![vidcut_commands::ClipAttribute::Opacity],
            keyframes: vidcut_commands::PasteKeyTiming::None,
            ripple: false,
            flags: vec!["blue".into()],
            saved_at: Some(42),
        };
        let slots = store.set_register(3, Some(&reg)).unwrap();
        assert_eq!(slots[2].register(), Some(&reg));
        store.close();
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.registers().unwrap()[2].register(), Some(&reg));
        let dirty: i64 = reopened
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT external_dirty FROM history_meta WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        assert_eq!(dirty, 0);
        reopened.close();
        let replaced = Store::replace(&path, &project).unwrap();
        assert_eq!(
            replaced.registers().unwrap(),
            vidcut_commands::registers::empty_slots()
        );
    }

    #[test]
    fn unreadable_project_register_does_not_hide_others_and_can_be_cleared() {
        use vidcut_commands::registers::Slot;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &Project::new(Settings::default())).unwrap();
        let reg = vidcut_commands::registers::Register {
            name: "Look".into(),
            clips: Vec::new(),
            fps: Settings::default().fps,
            attributes: vec![vidcut_commands::ClipAttribute::Opacity],
            keyframes: vidcut_commands::PasteKeyTiming::Maintain,
            ripple: false,
            flags: Vec::new(),
            saved_at: None,
        };
        store.set_register(1, Some(&reg)).unwrap();
        store
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO registers (slot, data) VALUES (2, '{\"name\": 7}')",
                    [],
                )
                .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();

        let slots = store.registers().unwrap();
        assert_eq!(slots[0], Slot::Filled(reg.clone()));
        assert!(matches!(slots[1], Slot::Unreadable(_)));
        assert_eq!(slots[2], Slot::Empty);

        let cleared = store.set_register(2, None).unwrap();
        assert_eq!(cleared[0], Slot::Filled(reg));
        assert_eq!(cleared[1], Slot::Empty);
    }
}
