use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::editor::{Editor, Entry, History, Moved};
use crate::history::{self, HistoryDb, HistoryMeta, compress_bytes, decompress_bytes};
use vidcut_project::camera_raw::ClipCameraRaw;
use vidcut_project::change::Change;
use vidcut_project::dirs::windows_absolute;
use vidcut_project::error::{Error, Result};
use vidcut_project::lru::Lru;
use vidcut_project::model::{
    Album, Clip, ClipAudio, ClipCache, ClipFilter, ClipRetime, ColorGroup, Compound, Cue, Effects,
    Generator, Grade, GradeVersions, Kept, Marker, Marks, Media, MediaPool, Memory, NextIds,
    OpenCompound, PathSample, Picture, Project, RenderJob, RenderRange, Settings, SharedNode,
    Speakers, Speed, Still, SubtitleStyle, SubtitleTrack, SyncGroup, Takes, TapeMarks, Timeline,
    TimelineSettings, Title, Tool, Track, TrackKind, TrackView, Tracks, Transition, Transitions,
    VoiceIsolation,
};
use vidcut_project::shared::{Shared, SharedVec};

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
    id TEXT PRIMARY KEY,
    ord INTEGER NOT NULL,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE timelines (
    id TEXT PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE tracks (
    owner TEXT NOT NULL,
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    kind TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE clips (
    owner TEXT NOT NULL,
    id TEXT NOT NULL,
    duration INTEGER NOT NULL,
    media_id TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE clip_state (
    owner TEXT NOT NULL,
    id TEXT NOT NULL,
    track_id TEXT NOT NULL,
    start INTEGER NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (owner, id)
);
CREATE INDEX idx_clip_state_row_start ON clip_state (owner, track_id, start);
CREATE TABLE transitions (
    owner TEXT NOT NULL,
    track_id TEXT NOT NULL,
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (owner, track_id, id)
);
CREATE INDEX idx_transitions_owner_track_ord ON transitions (owner, track_id, ord);
CREATE TABLE subtitles (
    tl_id TEXT NOT NULL,
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (tl_id, id)
);
CREATE TABLE cues (
    tl_id TEXT NOT NULL,
    sub_id TEXT NOT NULL,
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    start INTEGER NOT NULL,
    duration INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (tl_id, sub_id, id)
);
CREATE TABLE compounds (
    id TEXT PRIMARY KEY,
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
CREATE TRIGGER tr_clip_state_i AFTER INSERT ON clip_state BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_clip_state_u AFTER UPDATE ON clip_state BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_clip_state_d AFTER DELETE ON clip_state BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_i AFTER INSERT ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_u AFTER UPDATE ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_subtitles_d AFTER DELETE ON subtitles BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_i AFTER INSERT ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_u AFTER UPDATE ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_cues_d AFTER DELETE ON cues BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_i AFTER INSERT ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_u AFTER UPDATE ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_compounds_d AFTER DELETE ON compounds BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_transitions_i AFTER INSERT ON transitions BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_transitions_u AFTER UPDATE ON transitions BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
CREATE TRIGGER tr_transitions_d AFTER DELETE ON transitions BEGIN UPDATE history_meta SET external_dirty = 1 WHERE id = 1 AND external_dirty = 0; END;
";

#[derive(Debug, Clone)]
pub struct SavedSteps {
    generation: u64,
    prev_seq: i64,
    last_seq: i64,
    events: Vec<history::StepEvent>,
}

impl SavedSteps {
    pub fn apply(&self, cache: &mut history::StepsCache, path: &Path) -> bool {
        cache.advance(
            path,
            self.generation,
            self.prev_seq,
            self.last_seq,
            &self.events,
        )
    }
}

#[derive(Debug, Clone)]
pub struct Saved {
    pub compact: bool,
    pub steps: Option<SavedSteps>,
}

pub struct SaveBatch {
    pub(crate) project: Arc<Project>,
    pub(crate) moved: Vec<Moved>,
}

impl SaveBatch {
    pub(crate) fn new(project: Arc<Project>, moved: Vec<Moved>) -> Self {
        Self { project, moved }
    }

    pub fn extend(&mut self, mut other: SaveBatch) {
        self.project = other.project;
        self.moved.append(&mut other.moved);
    }
}

pub struct SaveCommit {
    pub(crate) meta: HistoryMeta,
    pub(crate) added: Vec<history::Added>,
    pub(crate) seq: Option<i64>,
    pub(crate) project: Arc<Project>,
    pub(crate) consumed: usize,
    pub(crate) saved: Saved,
}

pub enum SyncSave {
    Saved(SaveCommit),
    Stale(Box<Editor>),
}

pub struct LiveWriter {
    store: Store,
    last_id: Option<FileId>,
    last_dv: Option<i64>,
    last_saved: Option<Arc<Project>>,
    db_generation: u64,
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId(u64, u64);

#[cfg(not(unix))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId;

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
    conn: Mutex<(Option<FileId>, Option<Connection>)>,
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
            conn: Mutex::new((None, None)),
            blob_hashes: Mutex::new(Lru::new()),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct MetaRow<'a> {
    settings: Cow<'a, Settings>,
    recent: Cow<'a, [String]>,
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
            tracks: _,
            compounds: _,
            nested: _,
            compound_path,
            marks: _,
            tape_marks,
            markers: _,
            subtitles: _,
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
    id: Cow<'a, str>,
    name: Cow<'a, str>,
    bin: Cow<'a, str>,
    start_tc: i64,
    own: Option<TimelineSettings>,
    grade: Cow<'a, Option<Grade>>,
    render: RenderRange,
    clip_filter: Cow<'a, ClipFilter>,
    buses: Cow<'a, Option<Vec<vidcut_project::model::Bus>>>,
    monitor: Cow<'a, Option<String>>,
    vcas: Cow<'a, [vidcut_project::model::Vca]>,
    automation: bool,
    nested_end: Option<i64>,
    offline_ref: Cow<'a, Option<vidcut_project::model::OfflineRef>>,
    marks: Cow<'a, Marks>,
    markers: Cow<'a, [Marker]>,
}

impl<'a> TimelineRow<'a> {
    fn of(p: &'a Project, t: &'a Timeline) -> Self {
        let Timeline {
            id,
            name,
            bin,
            start_tc,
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
            tracks: _,
            marks: _,
            markers: _,
            subtitles: _,
        } = t;
        let (_, marks, markers, _) = timeline_sheet(p, t);
        Self {
            id: Cow::Borrowed(id.as_str()),
            name: Cow::Borrowed(name.as_str()),
            bin: Cow::Borrowed(bin.as_str()),
            start_tc: *start_tc,
            own: *own,
            grade: Cow::Borrowed(grade),
            render: *render,
            clip_filter: Cow::Borrowed(clip_filter),
            buses: Cow::Borrowed(buses),
            monitor: Cow::Borrowed(monitor),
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
    id: Cow<'a, str>,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(
        default,
        skip_serializing_if = "vidcut_project::model::MulticamAudio::is_source"
    )]
    multicam_audio: vidcut_project::model::MulticamAudio,
}

impl<'a> CompoundRow<'a> {
    fn of(p: &'a Project, k: &'a Compound) -> Self {
        let Compound {
            id,
            name,
            bin,
            removed,
            sequence_id,
            fps,
            drop_frame,
            start_tc,
            frames,
            tracks: _,
            marks: _,
            markers: _,
            kept_otio,
            multicam,
            multicam_audio,
        } = k;
        let (_, marks, markers) = compound_sheet(p, k);
        Self {
            id: Cow::Borrowed(id.as_str()),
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
            multicam: *multicam,
            multicam_audio: *multicam_audio,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TrackRow<'a> {
    id: Cow<'a, str>,
    kind: TrackKind,
    locked: bool,
    muted: bool,
    solo: bool,
    solo_safe: bool,
    volume_db: f64,
    voice_isolation: Option<VoiceIsolation>,
    dialogue_leveler: Option<vidcut_project::model::DialogueLeveler>,
    duck: Cow<'a, Option<vidcut_project::model::Duck>>,
    inserts: Cow<'a, [vidcut_project::model::Insert]>,
    effects_in: bool,
    effects_order: vidcut_project::model::EffectsOrder,
    trim_db: f64,
    polarity: bool,
    equalizer: Cow<'a, Option<vidcut_project::model::TrackEqualizer>>,
    dynamics: Cow<'a, Option<vidcut_project::model::TrackDynamics>>,
    pan: f64,
    pan_on: bool,
    video_enabled: bool,
    format: vidcut_project::model::TrackFormat,
    outputs: Cow<'a, [String]>,
    sends: Cow<'a, [vidcut_project::model::BusSend]>,
    vca: Cow<'a, Option<String>>,
    automation: Cow<'a, vidcut_project::automation::Automation>,
    automation_armed: bool,
    name: Cow<'a, Option<String>>,
    sync_lock: bool,
    auto_select: bool,
    color: Cow<'a, Option<String>>,
    position_lock: bool,
    render_cache: bool,
    monitor: bool,
    adc: bool,
}

impl<'a> TrackRow<'a> {
    fn of(t: TrackView<'a>) -> Self {
        let Track {
            id,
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
            transitions: _,
            render_cache,
            monitor,
            adc,
        } = t.head;
        Self {
            id: Cow::Borrowed(id.as_str()),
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
            vca: Cow::Borrowed(vca),
            automation: Cow::Borrowed(automation),
            automation_armed: *automation_armed,
            name: Cow::Borrowed(name),
            sync_lock: *sync_lock,
            auto_select: *auto_select,
            color: Cow::Borrowed(color),
            position_lock: *position_lock,
            render_cache: *render_cache,
            monitor: *monitor,
            adc: *adc,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct SubtitleTrackRow<'a> {
    id: Cow<'a, str>,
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
            id,
            name,
            language,
            shown,
            destination,
            locked,
            style,
            cues: _,
        } = s;
        Self {
            id: Cow::Borrowed(id.as_str()),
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
    let sync = if remote {
        "PRAGMA synchronous = FULL; PRAGMA temp_store = MEMORY;"
    } else {
        "PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;"
    };
    conn.execute_batch(sync)
}

pub(crate) fn settle(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
}

fn configure_conn(conn: &Connection, path: &Path, writable: bool) -> rusqlite::Result<()> {
    configure_journal(conn, vidcut_project::dirs::on_network(path), writable)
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

fn query_data_version(conn: &Connection, path: &Path) -> Result<i64> {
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

fn sqlite_err(path: &Path, e: rusqlite::Error) -> Error {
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

struct SaveMeta {
    meta: HistoryMeta,
    added: Vec<history::Added>,
    seq: Option<i64>,
    saved: Saved,
}

impl SaveBatch {
    #[cfg(test)]
    fn from_editor(editor: &Editor) -> Self {
        Self {
            project: editor.project_arc(),
            moved: editor.moved().to_vec(),
        }
    }
}

impl LiveWriter {
    pub fn save_batch(&mut self, batch: &SaveBatch) -> Result<Option<SaveCommit>> {
        let mut guard = self.store.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self
            .store
            .live_conn(&mut guard, &mut self.last_id, &mut self.last_dv)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| sqlite_err(&self.store.path, e))?;
        let dv = query_data_version(&tx, &self.store.path)?;
        if self.last_dv != Some(dv) {
            return Ok(None);
        }
        let meta = self.store.write_batch_in_tx(
            &tx,
            self.last_saved.as_deref(),
            &batch.project,
            &batch.moved,
            Some(self.db_generation),
            None,
        )?;
        tx.commit().map_err(|e| sqlite_err(&self.store.path, e))?;
        self.last_dv = Some(query_data_version(conn, &self.store.path)?);
        self.last_saved = Some(batch.project.clone());
        self.db_generation = meta.meta.generation;
        Ok(Some(SaveCommit {
            meta: meta.meta,
            added: meta.added,
            seq: meta.seq,
            project: batch.project.clone(),
            consumed: batch.moved.len(),
            saved: meta.saved,
        }))
    }

    pub fn save_or_reload(&mut self, batch: &SaveBatch, opened: u64) -> Result<SyncSave> {
        if let Some(commit) = self.save_batch(batch)? {
            return Ok(SyncSave::Saved(commit));
        }
        let Some(mut editor) = self.reload_if_changed(opened)? else {
            return Err(Error::conflict(
                "the project file changed concurrently; retry",
            ));
        };
        editor.opened_at(opened);
        Ok(SyncSave::Stale(Box::new(editor)))
    }

    pub fn reload_if_changed(&mut self, opened: u64) -> Result<Option<Editor>> {
        let mut guard = self.store.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self
            .store
            .live_conn(&mut guard, &mut self.last_id, &mut self.last_dv)?;
        let read = read_tx(conn, &self.store.path, |tx| {
            let dv = query_data_version(tx, &self.store.path)?;
            if self.last_dv == Some(dv) {
                return Ok(None);
            }
            let mut editor = self.store.load_in(tx)?;
            editor.opened_at(opened);
            Ok(Some((editor, dv)))
        })?;
        Ok(read.map(|(editor, dv)| {
            self.last_dv = Some(dv);
            self.last_saved = editor.saved_arc();
            self.db_generation = editor.db_generation();
            editor
        }))
    }

    pub fn is_unchanged(&mut self) -> Result<bool> {
        let mut guard = self.store.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self
            .store
            .live_conn(&mut guard, &mut self.last_id, &mut self.last_dv)?;
        read_tx(conn, &self.store.path, |tx| {
            let dv = query_data_version(tx, &self.store.path)?;
            Ok(self.last_dv == Some(dv))
        })
    }

    pub fn close(&mut self) {
        self.store.close();
    }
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
        let dir = vidcut_project::dirs::canonical(parent).map_err(|e| io(path, e))?;
        let (temp, handle) = vidcut_project::temp::file(path).map_err(|e| io(path, e))?;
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
            if !vidcut_project::dirs::on_network(temp.path()) {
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
        let path = vidcut_project::dirs::canonical(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::not_found(format!("no project file {}", path.display()))
            } else {
                io(path, e)
            }
        })?;
        Ok(Self {
            path,
            conn: Mutex::new((None, None)),
            blob_hashes: Mutex::new(Lru::new()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("/"))
    }

    pub(crate) fn history_db(&self) -> HistoryDb {
        HistoryDb::new(self.path.clone())
    }

    pub fn close(&self) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = None;
        let Some(mut conn) = guard.1.take() else {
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
        let current_id = file_id_of(&self.path);
        if guard.0 != current_id {
            guard.1 = None;
            guard.0 = current_id;
        }
        if guard.1.is_none() {
            guard.1 = Some(open_conn(&self.path)?);
        }
        let conn = guard.1.as_mut().expect("connection opened");
        f(conn)
    }

    fn live_conn<'a>(
        &self,
        guard: &'a mut (Option<FileId>, Option<Connection>),
        last_id: &mut Option<FileId>,
        last_dv: &mut Option<i64>,
    ) -> Result<&'a mut Connection> {
        let current_id = file_id_of(&self.path);
        if *last_id != current_id || guard.0 != current_id {
            guard.1 = None;
            *last_id = current_id;
            guard.0 = current_id;
        }
        if guard.1.is_none() {
            guard.1 = Some(open_conn(&self.path)?);
            *last_dv = None;
        }
        Ok(guard.1.as_mut().expect("connection opened"))
    }

    pub fn open_live(&self, opened: u64) -> Result<(Editor, LiveWriter)> {
        let writer_store = self.clone();
        let mut last_id = None;
        let mut last_dv = None;
        let mut editor = {
            let mut guard = writer_store.conn.lock().unwrap_or_else(|e| e.into_inner());
            let conn = writer_store.live_conn(&mut guard, &mut last_id, &mut last_dv)?;
            let (mut editor, dv) = read_tx(conn, &writer_store.path, |tx| {
                let dv = query_data_version(tx, &writer_store.path)?;
                Ok((writer_store.load_in(tx)?, dv))
            })?;
            editor.opened_at(opened);
            last_dv = Some(dv);
            editor
        };
        let writer = LiveWriter {
            store: writer_store,
            last_id,
            last_dv,
            last_saved: editor.saved_arc(),
            db_generation: editor.db_generation(),
        };
        let _ = &mut editor;
        Ok((editor, writer))
    }

    pub fn load(&self) -> Result<Editor> {
        self.with_conn(|conn| read_tx(conn, &self.path, |tx| self.load_in(tx)))
    }

    fn load_in(&self, conn: &Connection) -> Result<Editor> {
        let project =
            load_project_from_conn(conn, &self.path, self.dir(), Some(&self.blob_hashes))?;
        let meta = HistoryDb::read_meta_in(conn)?;
        if !meta.external_dirty {
            let seq = HistoryDb::last_seq_in(conn)?;
            let arc = Arc::new(project);
            return Ok(Editor::on_db(
                (*arc).clone(),
                self.history_db(),
                (meta.undo, meta.redo),
                meta.generation,
                Some((self.path.clone(), meta.generation, seq)),
                Some(arc),
            ));
        }
        let Some(mut last) = HistoryDb::last_saved_in(conn, self.dir()) else {
            return Ok(Editor::on_db(
                project,
                self.history_db(),
                (meta.undo, meta.redo),
                meta.generation,
                None,
                None,
            ));
        };
        for job in &mut last.queue {
            if let Some(now) = project.queue.iter().find(|j| j.id == job.id) {
                job.status.clone_from(&now.status);
            }
        }
        vidcut_edit::ops::clip_filter::copy_rendered(&project, &mut last);
        let mut editor = Editor::on_db(
            last,
            self.history_db(),
            (meta.undo, meta.redo),
            meta.generation,
            None,
            None,
        );
        editor.record_external(project);
        Ok(editor)
    }

    pub fn rev(&self) -> Result<u64> {
        let query = |conn: &Connection| {
            conn.query_row("SELECT rev FROM meta WHERE id = 1", [], |r| r.get(0))
                .map_err(|e| {
                    Error::invalid(format!(
                        "{} is not a vidcut project: {e}",
                        self.path.display()
                    ))
                })
        };
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let current_id = file_id_of(&self.path);
        if guard.0 != current_id {
            guard.1 = None;
            guard.0 = current_id;
        }
        if guard.1.is_none() {
            match open_conn(&self.path) {
                Ok(conn) => guard.1 = Some(conn),
                Err(_) => return query(&open_ro_or_rw(&self.path)?),
            }
        }
        query(guard.1.as_ref().expect("connection opened"))
    }

    pub fn load_project(&self) -> Result<Editor> {
        let mut conn = open_ro_or_rw(&self.path)?;
        let (project, meta, seq) = read_tx(&mut conn, &self.path, |tx| {
            let project =
                load_project_from_conn(tx, &self.path, self.dir(), Some(&self.blob_hashes))?;
            Ok((
                project,
                HistoryDb::read_meta_in(tx)?,
                HistoryDb::last_seq_in(tx)?,
            ))
        })?;
        let arc = Arc::new(project);
        Ok(Editor::on_db(
            (*arc).clone(),
            self.history_db(),
            (meta.undo, meta.redo),
            meta.generation,
            Some((self.path.clone(), meta.generation, seq)),
            Some(arc),
        ))
    }

    pub fn project_at(
        &self,
        past: &mut crate::past::Past,
        current: Project,
        step: usize,
    ) -> Result<std::sync::Arc<Project>> {
        let db = self.history_db();
        let meta = db.meta()?;
        past.project_at(
            &Editor::on_db(
                current,
                db,
                (meta.undo, meta.redo),
                meta.generation,
                None,
                None,
            ),
            step,
        )
    }

    pub fn version_at(
        &self,
        past: &mut crate::past::Past,
        current: Project,
        id: u64,
        k: usize,
    ) -> Result<std::sync::Arc<Project>> {
        let db = self.history_db();
        let meta = db.meta()?;
        past.version_at(
            &Editor::on_db(
                current,
                db,
                (meta.undo, meta.redo),
                meta.generation,
                None,
                None,
            ),
            id,
            k,
        )
    }

    pub fn transact<T>(&self, f: impl FnOnce(&mut Editor) -> Result<T>) -> Result<T> {
        let (out, compact) = self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            let mut editor = self.load_in(&tx)?;
            let was = editor.unsaved();
            let out = f(&mut editor)?;
            if editor.unsaved() == was {
                return Ok((out, false));
            }
            let commit = self.save_in_tx(&tx, &editor)?;
            tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
            Ok((out, commit.saved.compact))
        })?;
        if compact {
            let _ = self.compact();
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn save(&self, editor: &mut Editor) -> Result<Saved> {
        let batch = SaveBatch::from_editor(editor);
        self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            let meta = self.save_in_tx(&tx, editor)?;
            tx.commit().map_err(|e| sqlite_err(&self.path, e))?;
            editor.commit_saved(
                self.history_db(),
                (meta.meta.undo, meta.meta.redo),
                meta.meta.generation,
                meta.seq,
                batch.project,
                meta.added,
            );
            Ok(meta.saved)
        })
    }

    fn save_in_tx(&self, tx: &Transaction<'_>, editor: &Editor) -> Result<SaveMeta> {
        self.write_batch_in_tx(
            tx,
            editor.saved_state(),
            editor.project(),
            editor.moved(),
            editor.has_db().then(|| editor.db_generation()),
            Some(editor.held()),
        )
    }

    fn write_batch_in_tx(
        &self,
        tx: &Transaction<'_>,
        saved_state: Option<&Project>,
        project: &Project,
        moved: &[Moved],
        db_generation: Option<u64>,
        fallback_held: Option<&History>,
    ) -> Result<SaveMeta> {
        sync_project(
            tx,
            self.dir(),
            saved_state,
            project,
            Some(&self.blob_hashes),
        )?;
        let meta = HistoryDb::read_meta_in(tx)?;
        let mut added = Vec::new();
        let mut steps = None;
        let mut seq = None;
        let new_meta = if let Some(known_gen) = db_generation {
            if moved.is_empty() {
                meta
            } else {
                if known_gen != meta.generation {
                    let mut u = meta.undo;
                    let mut r = meta.redo;
                    for m in moved {
                        match m {
                            Moved::Step(_) => {
                                u += 1;
                                r = 0;
                            }
                            Moved::Undo(n) => {
                                if (*n as usize) > u {
                                    return Err(Error::conflict(
                                        "history was compacted past this undo",
                                    ));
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
                let out = HistoryDb::append_in(tx, self.dir(), &meta, moved)?;
                added = out.added;
                seq = Some(out.last_seq);
                steps = Some(SavedSteps {
                    generation: out.meta.generation,
                    prev_seq: out.prev_seq,
                    last_seq: out.last_seq,
                    events: out.events,
                });
                out.meta
            }
        } else {
            let mut rel_proj = project.clone();
            relativize_project(&mut rel_proj, self.dir());
            let mut rel_h = fallback_held.cloned().unwrap_or_default();
            relativize_history(&mut rel_h, self.dir());
            let mut base = serde_json::to_value(&rel_proj).map_err(json_err)?;
            for e in rel_h.undo.iter().rev() {
                e.change.apply(&mut base, false).map_err(Error::internal)?;
            }
            HistoryDb::write_whole_in(tx, &base, &rel_h, meta.generation + 1, None, true)?
        };
        clear_dirty(tx, &self.path)?;
        let compact = history::due(&new_meta);
        Ok(SaveMeta {
            meta: new_meta,
            added,
            seq,
            saved: Saved { compact, steps },
        })
    }

    pub fn compact(&self) -> Result<()> {
        self.history_db().compact()
    }

    pub fn registers(&self) -> Result<vidcut_edit::registers::Slots> {
        self.with_conn(|conn| {
            read_tx(conn, &self.path, |tx| {
                let mut slots = vidcut_edit::registers::empty_slots();
                let mut stmt = tx
                    .prepare_cached("SELECT slot, data FROM registers ORDER BY slot ASC")
                    .map_err(|e| sqlite_err(&self.path, e))?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                    .map_err(|e| sqlite_err(&self.path, e))?;
                for row in rows {
                    let (slot, data) = row.map_err(|e| sqlite_err(&self.path, e))?;
                    if let Ok(slot_u8) = u8::try_from(slot)
                        && let Ok(idx) = vidcut_edit::registers::check_slot(slot_u8)
                    {
                        slots[idx] = vidcut_edit::registers::Slot::parse(&data);
                    }
                }
                Ok(slots)
            })
        })
    }

    pub fn set_register(
        &self,
        slot: u8,
        reg: Option<&vidcut_edit::registers::Register>,
    ) -> Result<vidcut_edit::registers::Slots> {
        vidcut_edit::registers::check_slot(slot)?;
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
            Ok(())
        })?;
        self.registers()
    }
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
    let mut clips_by: HashMap<(String, String), Vec<Clip>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached(
                "SELECT c.owner, s.track_id, c.data, s.start, s.enabled \
                 FROM clips c \
                 JOIN clip_state s ON s.owner = c.owner AND s.id = c.id \
                 ORDER BY s.start ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: String = r.get(0).map_err(|e| sqlite_err(path, e))?;
            let track_id: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let mut clip = decode_clip(
                conn,
                path,
                &raw,
                &mut frame_cache,
                &mut sample_cache,
                blob_hashes,
            )?;
            clip.start = r.get(3).map_err(|e| sqlite_err(path, e))?;
            clip.enabled = r.get::<_, i64>(4).map_err(|e| sqlite_err(path, e))? != 0;
            clips_by.entry((owner, track_id)).or_default().push(clip);
        }
    }

    let mut transitions_by: HashMap<(String, String), Vec<Transition>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT owner, track_id, data FROM transitions ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: String = r.get(0).map_err(|e| sqlite_err(path, e))?;
            let track_id: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let tr: Transition = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            transitions_by
                .entry((owner, track_id))
                .or_default()
                .push(tr);
        }
    }

    let mut tracks_by: HashMap<String, Vec<Track>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT owner, data FROM tracks ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: String = r.get(0).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let tr: TrackRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let transitions = transitions_by
                .remove(&(owner.clone(), tr.id.to_string()))
                .unwrap_or_default();
            let clips = clips_by
                .remove(&(owner.clone(), tr.id.to_string()))
                .unwrap_or_default();
            let mut layers = Vec::new();
            let row = |layers: &Vec<_>| row_id(&tr.id, layers.len() + 1).into_owned();
            while let Some(l) = clips_by.remove(&(owner.clone(), row(&layers))) {
                layers.push(l.into());
            }
            tracks_by.entry(owner).or_default().push(Track {
                id: tr.id.into_owned(),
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
                vca: tr.vca.into_owned(),
                automation: tr.automation.into_owned(),
                automation_armed: tr.automation_armed,
                name: tr.name.into_owned(),
                sync_lock: tr.sync_lock,
                auto_select: tr.auto_select,
                color: tr.color.into_owned(),
                position_lock: tr.position_lock,
                transitions: transitions.into(),
                render_cache: tr.render_cache,
                monitor: tr.monitor,
                adc: tr.adc,
            });
        }
    }

    let mut cues_by: HashMap<(String, String), Vec<Cue>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT tl_id, sub_id, data FROM cues ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: String = r.get(0).map_err(|e| sqlite_err(path, e))?;
            let sub_id: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let cue: Cue = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            cues_by.entry((tl_id, sub_id)).or_default().push(cue);
        }
    }

    let mut subs_by: HashMap<String, Vec<SubtitleTrack>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT tl_id, data FROM subtitles ORDER BY ord ASC")
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: String = r.get(0).map_err(|e| sqlite_err(path, e))?;
            let raw: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let sr: SubtitleTrackRow = serde_json::from_str(&raw).map_err(|e| {
                Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
            })?;
            let cues = cues_by
                .remove(&(tl_id.clone(), sr.id.to_string()))
                .unwrap_or_default();
            subs_by.entry(tl_id).or_default().push(SubtitleTrack {
                id: sr.id.into_owned(),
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
            let owner = format!("t:{}", tr.id);
            let tracks = tracks_by.remove(&owner).unwrap_or_default();
            let subtitles = subs_by.remove(tr.id.as_ref()).unwrap_or_default();
            out.push(Timeline {
                id: tr.id.into_owned(),
                name: tr.name.into_owned(),
                bin: tr.bin.into_owned(),
                start_tc: tr.start_tc,
                own: tr.own,
                grade: tr.grade.into_owned(),
                render: tr.render,
                clip_filter: tr.clip_filter.into_owned(),
                buses: tr.buses.into_owned(),
                monitor: tr.monitor.into_owned(),
                vcas: tr.vcas.into_owned(),
                automation: tr.automation,
                nested_end: tr.nested_end,
                offline_ref: tr.offline_ref.into_owned(),
                tracks: tracks.into(),
                marks: tr.marks.into_owned(),
                markers: tr.markers.into_owned().into(),
                subtitles: subtitles.into(),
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
            let owner = format!("c:{}", kr.id);
            let tracks = tracks_by.remove(&owner).unwrap_or_default();
            out.push(Compound {
                id: kr.id.into_owned(),
                name: kr.name.into_owned(),
                bin: kr.bin.into_owned(),
                removed: kr.removed,
                sequence_id: kr.sequence_id.into_owned(),
                fps: kr.fps,
                drop_frame: kr.drop_frame,
                start_tc: kr.start_tc,
                frames: kr.frames,
                tracks: tracks.into(),
                marks: kr.marks.into_owned(),
                markers: kr.markers.into_owned().into(),
                kept_otio: kr.kept_otio.into_owned(),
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
        tracks: Tracks::default(),
        compounds: compounds.into(),
        nested: SharedVec::new(),
        compound_path: meta.compound_path.into_owned(),
        marks: Marks::default(),
        tape_marks: meta.tape_marks.into_owned(),
        markers: SharedVec::new(),
        subtitles: SharedVec::new(),
        timelines: timelines.into(),
        recent: meta.recent.into_owned(),
        next_id: meta.next_id.into_owned(),
        bins: meta.bins.into_owned(),
        groups: meta.groups.into_owned(),
        speakers: meta.speakers.into_owned(),
        queue: meta.queue.into_owned(),
        stills: meta.stills.into_owned(),
        shared_nodes: meta.shared_nodes.into_owned(),
        albums: meta.albums.into_owned(),
        color_groups: meta.color_groups.into_owned(),
        memories: meta.memories.into_owned(),
    };
    project.check_out();
    vidcut_project::nesting::synced(&mut project);
    resolve_paths(&mut project, dir);
    let problems = vidcut_edit::validate::violations(&project);
    if !problems.is_empty() {
        return Err(Error::invalid(format!(
            "{} is inconsistent: {}",
            path.display(),
            problems.join("; ")
        )));
    }
    Ok(project)
}

fn sync_project(
    tx: &Transaction<'_>,
    dir: &Path,
    old: Option<&Project>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let mut row = MetaRow::of(new);
    if old.is_none_or(|old| MetaRow::of(old) != row) {
        relativize_settings(row.settings.to_mut(), dir);
        let data = serde_json::to_string(&row).map_err(json_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (id, rev, edited, data) VALUES (1, ?1, ?2, ?3)",
            params![new.rev, new.edited, data],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    } else if old.is_some_and(|old| (old.rev, old.edited) != (new.rev, new.edited)) {
        tx.execute(
            "UPDATE meta SET rev = ?1, edited = ?2 WHERE id = 1",
            params![new.rev, new.edited],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    }

    sync_media(tx, dir, old.map(|p| &p.media), &new.media)?;
    sync_timelines(tx, old, new, blob_hashes)?;
    sync_compounds(tx, old, new, blob_hashes)?;
    Ok(())
}

fn sync_media(
    tx: &Transaction<'_>,
    dir: &Path,
    old: Option<&MediaPool>,
    new: &MediaPool,
) -> Result<()> {
    if let Some(old) = old {
        if old == new {
            return Ok(());
        }
        let keep: HashSet<&str> = new.iter().map(|m| m.id.as_str()).collect();
        let mut del = tx
            .prepare_cached("DELETE FROM media WHERE id = ?1")
            .map_err(|e| Error::internal(e.to_string()))?;
        for m in old {
            if !keep.contains(m.id.as_str()) {
                del.execute(params![m.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
            }
        }
        let old_map: HashMap<&str, (usize, &Media)> = old
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id.as_str(), (i, m)))
            .collect();
        let mut ins = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO media (id, ord, path, name, bin, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for (ord, m) in new.iter().enumerate() {
            if old_map.get(m.id.as_str()) == Some(&(ord, m)) {
                continue;
            }
            let mut rel = m.clone();
            relativize_media(&mut rel, dir);
            let data = serde_json::to_string(&rel).map_err(json_err)?;
            ins.execute(params![
                rel.id,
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
            rel.id,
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

fn timeline_sheet<'a>(
    p: &'a Project,
    t: &'a Timeline,
) -> (
    &'a Tracks,
    &'a Marks,
    &'a Vec<Marker>,
    &'a SharedVec<SubtitleTrack>,
) {
    if p.checked_out_timeline() == Some(t.id.as_str()) {
        (&p.tracks, &p.marks, &p.markers, &p.subtitles)
    } else {
        (&t.tracks, &t.marks, &t.markers, &t.subtitles)
    }
}

fn sync_timelines(
    tx: &Transaction<'_>,
    old: Option<&Project>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    if let Some(old) = old {
        let keep: HashSet<&str> = new.timelines.iter().map(|t| t.id.as_str()).collect();
        for t in &old.timelines {
            if !keep.contains(t.id.as_str()) {
                let owner = format!("t:{}", t.id);
                tx.execute("DELETE FROM cues WHERE tl_id = ?1", params![t.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM subtitles WHERE tl_id = ?1", params![t.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM transitions WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM clip_state WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM clips WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM tracks WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM timelines WHERE id = ?1", params![t.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
            }
        }
    } else {
        tx.execute("DELETE FROM cues", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM subtitles", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM transitions WHERE owner LIKE 't:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM clip_state WHERE owner LIKE 't:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM clips WHERE owner LIKE 't:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM tracks WHERE owner LIKE 't:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM timelines", [])
            .map_err(|e| Error::internal(e.to_string()))?;
    }

    let old_map: HashMap<&str, (usize, &Timeline)> = old
        .map(|p| {
            p.timelines
                .iter()
                .enumerate()
                .map(|(i, t)| (t.id.as_str(), (i, t)))
                .collect()
        })
        .unwrap_or_default();

    for (ord, new_t) in new.timelines.iter().enumerate() {
        let (new_tracks, _, _, new_subs) = timeline_sheet(new, new_t);
        let row = TimelineRow::of(new, new_t);
        let old_entry =
            old.zip(old_map.get(new_t.id.as_str()).copied())
                .map(|(old, (old_ord, old_t))| {
                    (
                        old_ord,
                        TimelineRow::of(old, old_t),
                        timeline_sheet(old, old_t),
                    )
                });
        if old_entry
            .as_ref()
            .is_none_or(|(old_ord, old_row, _)| *old_ord != ord || *old_row != row)
        {
            let data = serde_json::to_string(&row).map_err(json_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO timelines (id, ord, name, bin, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![new_t.id, ord as i64, new_t.name, new_t.bin, data],
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        }
        let old_sheet = old_entry.map(|(_, _, sheet)| sheet);
        let owner = format!("t:{}", new_t.id);
        sync_tracks(
            tx,
            &owner,
            old_sheet.map(|(t, _, _, _)| t),
            new_tracks,
            blob_hashes,
        )?;
        sync_subtitles(tx, &new_t.id, old_sheet.map(|(_, _, _, s)| s), new_subs)?;
    }
    Ok(())
}

fn compound_sheet<'a>(p: &'a Project, k: &'a Compound) -> (&'a Tracks, &'a Marks, &'a Vec<Marker>) {
    if p.checked_out_compound() == Some(k.id.as_str()) {
        (&p.tracks, &p.marks, &p.markers)
    } else {
        (&k.tracks, &k.marks, &k.markers)
    }
}

fn sync_compounds(
    tx: &Transaction<'_>,
    old: Option<&Project>,
    new: &Project,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    if let Some(old) = old {
        let keep: HashSet<&str> = new.compounds.iter().map(|k| k.id.as_str()).collect();
        for k in &old.compounds {
            if !keep.contains(k.id.as_str()) {
                let owner = format!("c:{}", k.id);
                tx.execute("DELETE FROM transitions WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM clip_state WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM clips WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM tracks WHERE owner = ?1", params![owner])
                    .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute("DELETE FROM compounds WHERE id = ?1", params![k.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
            }
        }
    } else {
        tx.execute("DELETE FROM transitions WHERE owner LIKE 'c:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM clip_state WHERE owner LIKE 'c:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM clips WHERE owner LIKE 'c:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM tracks WHERE owner LIKE 'c:%'", [])
            .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute("DELETE FROM compounds", [])
            .map_err(|e| Error::internal(e.to_string()))?;
    }

    let old_map: HashMap<&str, (usize, &Compound)> = old
        .map(|p| {
            p.compounds
                .iter()
                .enumerate()
                .map(|(i, k)| (k.id.as_str(), (i, k)))
                .collect()
        })
        .unwrap_or_default();

    for (ord, new_k) in new.compounds.iter().enumerate() {
        let (new_tracks, _, _) = compound_sheet(new, new_k);
        let row = CompoundRow::of(new, new_k);
        let old_entry =
            old.zip(old_map.get(new_k.id.as_str()).copied())
                .map(|(old, (old_ord, old_k))| {
                    (
                        old_ord,
                        CompoundRow::of(old, old_k),
                        compound_sheet(old, old_k).0,
                    )
                });
        if old_entry
            .as_ref()
            .is_none_or(|(old_ord, old_row, _)| *old_ord != ord || *old_row != row)
        {
            let data = serde_json::to_string(&row).map_err(json_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO compounds (id, ord, name, data) VALUES (?1, ?2, ?3, ?4)",
                params![new_k.id, ord as i64, new_k.name, data],
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        }
        let owner = format!("c:{}", new_k.id);
        sync_tracks(
            tx,
            &owner,
            old_entry.map(|(_, _, t)| t),
            new_tracks,
            blob_hashes,
        )?;
    }
    Ok(())
}

fn upsert_track(tx: &Transaction<'_>, owner: &str, ord: usize, tr: TrackView<'_>) -> Result<()> {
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
    .execute(params![owner, tr.id, ord as i64, kind, data])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn row_id(track: &str, layer: usize) -> Cow<'_, str> {
    match layer {
        0 => track.into(),
        _ => format!("{track}/{layer}").into(),
    }
}

fn sync_transitions(
    tx: &Transaction<'_>,
    owner: &str,
    track_id: &str,
    old: Option<&Transitions>,
    new: &Transitions,
) -> Result<()> {
    let Some(old) = old else {
        if new.is_empty() {
            return Ok(());
        }
        let mut ins = tx
            .prepare_cached(
                "INSERT INTO transitions (owner, track_id, id, ord, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for (ord, tr) in new.iter().enumerate() {
            let data = serde_json::to_string(tr).map_err(json_err)?;
            ins.execute(params![owner, track_id, tr.id, ord as i64, data])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
        return Ok(());
    };
    if old.same(new) {
        return Ok(());
    }
    let old_s = &old[..];
    let new_s = &new[..];
    let mut prefix = 0;
    let min_len = old_s.len().min(new_s.len());
    while prefix < min_len && old_s[prefix] == new_s[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (old_s.len() - prefix).min(new_s.len() - prefix)
        && old_s[old_s.len() - 1 - suffix] == new_s[new_s.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &old_s[prefix..old_s.len() - suffix];
    let new_mid = &new_s[prefix..new_s.len() - suffix];
    if !old_mid.is_empty() {
        let keep: HashSet<&str> = new_mid.iter().map(|t| t.id.as_str()).collect();
        let mut del = tx
            .prepare_cached(
                "DELETE FROM transitions WHERE owner = ?1 AND track_id = ?2 AND id = ?3",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for tr in old_mid {
            if !keep.contains(tr.id.as_str()) {
                del.execute(params![owner, track_id, tr.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
            }
        }
    }
    if suffix > 0 && new_s.len() != old_s.len() {
        let delta = new_s.len() as i64 - old_s.len() as i64;
        let min_ord = (old_s.len() - suffix) as i64;
        tx.prepare_cached(
            "UPDATE transitions SET ord = ord + ?1 \
             WHERE owner = ?2 AND track_id = ?3 AND ord >= ?4",
        )
        .map_err(|e| Error::internal(e.to_string()))?
        .execute(params![delta, owner, track_id, min_ord])
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    if !new_mid.is_empty() {
        let mut ins = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO transitions (owner, track_id, id, ord, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for (i, tr) in new_mid.iter().enumerate() {
            let data = serde_json::to_string(tr).map_err(json_err)?;
            ins.execute(params![owner, track_id, tr.id, (prefix + i) as i64, data])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    Ok(())
}

const BULK_SQL_THRESHOLD: usize = 8;

fn sync_same_row(
    tx: &Transaction<'_>,
    owner: &str,
    row_name: &str,
    old_row: Option<vidcut_project::model::Clips<'_>>,
    edits: &[(&Clip, &Clip)],
    deletes: &HashSet<&str>,
    replaced_later: &HashSet<&str>,
) -> Result<()> {
    let mut done_ids: HashSet<&str> = HashSet::new();
    let mut bulk_enabled = None;
    if edits.len() >= BULK_SQL_THRESHOLD
        && let Some(old_row) = old_row
    {
        let mut flip_true = 0usize;
        let mut flip_false = 0usize;
        for (was, now) in edits {
            if now.enabled != was.enabled {
                if now.enabled {
                    flip_true += 1;
                } else {
                    flip_false += 1;
                }
            }
        }
        let target = if flip_true >= BULK_SQL_THRESHOLD && flip_false == 0 {
            Some(true)
        } else if flip_false >= BULK_SQL_THRESHOLD && flip_true == 0 {
            Some(false)
        } else {
            None
        };
        if let Some(target) = target {
            let flipped: HashSet<&str> = edits
                .iter()
                .filter(|(w, n)| n.enabled != w.enabled)
                .map(|(_, n)| n.id.as_str())
                .collect();
            let all_match = old_row.iter().all(|c| {
                let id = c.id.as_str();
                deletes.contains(id)
                    || replaced_later.contains(id)
                    || flipped.contains(id)
                    || c.enabled == target
            });
            if all_match {
                tx.prepare_cached(
                    "UPDATE clip_state SET enabled = ?1 WHERE owner = ?2 AND track_id = ?3",
                )
                .map_err(|e| Error::internal(e.to_string()))?
                .execute(params![i64::from(target), owner, row_name])
                .map_err(|e| Error::internal(e.to_string()))?;
                bulk_enabled = Some(target);
                for (was, now) in edits {
                    if now.start == was.start && now.enabled == target {
                        done_ids.insert(now.id.as_str());
                    }
                }
            }
        }
    }

    if edits.len() >= BULK_SQL_THRESHOLD
        && let Some(old_row) = old_row
    {
        let mut by_delta: HashMap<i64, Vec<(&Clip, &Clip)>> = HashMap::new();
        for &(was, now) in edits {
            if done_ids.contains(now.id.as_str()) {
                continue;
            }
            if (was.enabled == now.enabled || bulk_enabled == Some(now.enabled))
                && now.start != was.start
            {
                by_delta
                    .entry(now.start - was.start)
                    .or_default()
                    .push((was, now));
            }
        }
        if let Some((delta, group)) = by_delta
            .into_iter()
            .max_by_key(|(_, g)| g.len())
            .filter(|(_, g)| g.len() >= BULK_SQL_THRESHOLD)
        {
            let mut lo = i64::MAX;
            let mut hi = i64::MIN;
            let mut shifted_ids = HashSet::with_capacity(group.len());
            for (was, _) in &group {
                lo = lo.min(was.start);
                hi = hi.max(was.start);
                shifted_ids.insert(was.id.as_str());
            }
            let r_lo = old_row.partition_point(|c| c.start < lo);
            let r_hi = old_row.partition_point(|c| c.start <= hi);
            let contiguous = old_row.part(r_lo..r_hi).iter().all(|c| {
                let id = c.id.as_str();
                shifted_ids.contains(id) || deletes.contains(id) || replaced_later.contains(id)
            });
            if contiguous {
                tx.prepare_cached(
                    "UPDATE clip_state SET start = start + ?1 \
                     WHERE owner = ?2 AND track_id = ?3 AND start >= ?4 AND start <= ?5",
                )
                .map_err(|e| Error::internal(e.to_string()))?
                .execute(params![delta, owner, row_name, lo, hi])
                .map_err(|e| Error::internal(e.to_string()))?;
                for id in shifted_ids {
                    done_ids.insert(id);
                }
            }
        }
    }

    if done_ids.len() == edits.len() {
        return Ok(());
    }
    let mut upd = tx
        .prepare_cached(
            "UPDATE clip_state SET start = ?1, enabled = ?2 WHERE owner = ?3 AND id = ?4",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (_, now) in edits {
        if !done_ids.contains(now.id.as_str()) {
            upd.execute(params![now.start, i64::from(now.enabled), owner, now.id])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    Ok(())
}

fn sync_tracks(
    tx: &Transaction<'_>,
    owner: &str,
    old: Option<&Tracks>,
    new: &Tracks,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let Some(old) = old else {
        for (ord, t) in new.iter().enumerate() {
            upsert_track(tx, owner, ord, t)?;
            sync_transitions(tx, owner, &t.id, None, &t.transitions)?;
            for (layer, row) in (0..).map_while(|k| Some((k, t.row(k)?))) {
                for c in row {
                    put_clip(tx, owner, &row_id(&t.id, layer), c, blob_hashes)?;
                }
            }
        }
        return Ok(());
    };
    if old.same(new) {
        return Ok(());
    }
    let keep: HashSet<&str> = new.iter().map(|t| t.head.id.as_str()).collect();
    for t in old.iter().filter(|t| !keep.contains(t.id.as_str())) {
        tx.execute(
            "DELETE FROM transitions WHERE owner = ?1 AND track_id = ?2",
            params![owner, t.id],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
        tx.execute(
            "DELETE FROM tracks WHERE owner = ?1 AND id = ?2",
            params![owner, t.id],
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    }
    let old_map: HashMap<&str, (usize, TrackView<'_>)> = old
        .iter()
        .enumerate()
        .map(|(i, t)| (t.head.id.as_str(), (i, t)))
        .collect();
    for (ord, t) in new.iter().enumerate() {
        let was = old_map.get(t.id.as_str());
        if was.is_none_or(|&(old_ord, old_t)| {
            old_ord != ord || TrackRow::of(old_t) != TrackRow::of(t)
        }) {
            upsert_track(tx, owner, ord, t)?;
        }
        sync_transitions(
            tx,
            owner,
            &t.id,
            was.map(|(_, old_t)| &old_t.head.transitions),
            &t.transitions,
        )?;
    }
    let mut deletes: Vec<&str> = Vec::new();
    let mut delete_set: HashSet<&str> = HashSet::new();
    let mut same_row: HashMap<(&str, usize), Vec<(&Clip, &Clip)>> = HashMap::new();
    let mut relocates: Vec<((&str, usize), &Clip)> = Vec::new();
    let mut upserts: Vec<((&str, usize), &Clip)> = Vec::new();
    let mut replaced_later: HashSet<&str> = HashSet::new();
    for e in new.edited(old) {
        match (e.was, e.now) {
            (Some(was), Some(now)) if was.clip.same_but_start_and_enabled(now.clip) => {
                if was.track == now.track && was.layer == now.layer {
                    same_row
                        .entry((now.track, now.layer))
                        .or_default()
                        .push((was.clip, now.clip));
                } else {
                    replaced_later.insert(now.clip.id.as_str());
                    relocates.push(((now.track, now.layer), now.clip));
                }
            }
            (_, Some(now)) => {
                replaced_later.insert(now.clip.id.as_str());
                upserts.push(((now.track, now.layer), now.clip));
            }
            (Some(was), None) => {
                let id = was.clip.id.as_str();
                deletes.push(id);
                delete_set.insert(id);
            }
            (None, None) => {}
        }
    }
    if !deletes.is_empty() {
        let mut del_state = tx
            .prepare_cached("DELETE FROM clip_state WHERE owner = ?1 AND id = ?2")
            .map_err(|e| Error::internal(e.to_string()))?;
        let mut del_clip = tx
            .prepare_cached("DELETE FROM clips WHERE owner = ?1 AND id = ?2")
            .map_err(|e| Error::internal(e.to_string()))?;
        for id in &deletes {
            del_state
                .execute(params![owner, *id])
                .map_err(|e| Error::internal(e.to_string()))?;
            del_clip
                .execute(params![owner, *id])
                .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    for ((track, layer), edits) in &same_row {
        let row_name = row_id(track, *layer);
        let old_row = old_map.get(track).and_then(|(_, t)| t.row(*layer));
        sync_same_row(
            tx,
            owner,
            &row_name,
            old_row,
            edits,
            &delete_set,
            &replaced_later,
        )?;
    }
    if !relocates.is_empty() {
        let mut rel = tx
            .prepare_cached(
                "UPDATE clip_state SET track_id = ?1, start = ?2, enabled = ?3 WHERE owner = ?4 AND id = ?5",
            )
            .map_err(|e| Error::internal(e.to_string()))?;
        for ((track, layer), clip) in relocates {
            rel.execute(params![
                row_id(track, layer),
                clip.start,
                i64::from(clip.enabled),
                owner,
                clip.id,
            ])
            .map_err(|e| Error::internal(e.to_string()))?;
        }
    }
    for ((track, layer), clip) in upserts {
        put_clip(tx, owner, &row_id(track, layer), clip, blob_hashes)?;
    }
    Ok(())
}

fn put_clip(
    tx: &Transaction<'_>,
    owner: &str,
    row: &str,
    clip: &Clip,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<()> {
    let data = encode_clip(tx, clip, blob_hashes)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO clips \
         (owner, id, duration, media_id, data) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![owner, clip.id, clip.duration, clip.media, data])
    .map_err(|e| Error::internal(e.to_string()))?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO clip_state \
         (owner, id, track_id, start, enabled) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        owner,
        clip.id,
        row,
        clip.start,
        i64::from(clip.enabled),
    ])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn upsert_subtitle_track(
    tx: &Transaction<'_>,
    tl_id: &str,
    ord: usize,
    sr: &SubtitleTrack,
) -> Result<()> {
    let row = SubtitleTrackRow::of(sr);
    let data = serde_json::to_string(&row).map_err(json_err)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO subtitles (tl_id, id, ord, data) VALUES (?1, ?2, ?3, ?4)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![tl_id, sr.id, ord as i64, data])
    .map_err(|e| Error::internal(e.to_string()))?;
    Ok(())
}

fn sync_subtitles(
    tx: &Transaction<'_>,
    tl_id: &str,
    old: Option<&SharedVec<SubtitleTrack>>,
    new: &SharedVec<SubtitleTrack>,
) -> Result<()> {
    if let Some(old) = old {
        if SharedVec::ptr_eq(old, new) {
            return Ok(());
        }
        let keep: HashSet<&str> = new.iter().map(|s| s.id.as_str()).collect();
        for s in old {
            if !keep.contains(s.id.as_str()) {
                tx.execute(
                    "DELETE FROM cues WHERE tl_id = ?1 AND sub_id = ?2",
                    params![tl_id, s.id],
                )
                .map_err(|e| Error::internal(e.to_string()))?;
                tx.execute(
                    "DELETE FROM subtitles WHERE tl_id = ?1 AND id = ?2",
                    params![tl_id, s.id],
                )
                .map_err(|e| Error::internal(e.to_string()))?;
            }
        }
        let old_map: HashMap<&str, (usize, &SubtitleTrack)> = old
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), (i, s)))
            .collect();
        for (ord, new_s) in new.iter().enumerate() {
            let old_entry = old_map.get(new_s.id.as_str()).copied();
            if old_entry.is_none_or(|(old_ord, old_s)| {
                old_ord != ord || SubtitleTrackRow::of(old_s) != SubtitleTrackRow::of(new_s)
            }) {
                upsert_subtitle_track(tx, tl_id, ord, new_s)?;
            }
            sync_cues(
                tx,
                tl_id,
                &new_s.id,
                old_entry.map(|(_, s)| &s.cues),
                &new_s.cues,
            )?;
        }
        return Ok(());
    }
    for (ord, new_s) in new.iter().enumerate() {
        upsert_subtitle_track(tx, tl_id, ord, new_s)?;
        sync_cues(tx, tl_id, &new_s.id, None, &new_s.cues)?;
    }
    Ok(())
}

fn sync_cues(
    tx: &Transaction<'_>,
    tl_id: &str,
    sub_id: &str,
    old: Option<&SharedVec<Cue>>,
    new: &SharedVec<Cue>,
) -> Result<()> {
    if let Some(old) = old {
        if SharedVec::ptr_eq(old, new) {
            return Ok(());
        }
        let keep: HashSet<&str> = new.iter().map(|c| c.id.as_str()).collect();
        {
            let mut del = tx
                .prepare_cached("DELETE FROM cues WHERE tl_id = ?1 AND sub_id = ?2 AND id = ?3")
                .map_err(|e| Error::internal(e.to_string()))?;
            for c in old {
                if !keep.contains(c.id.as_str()) {
                    del.execute(params![tl_id, sub_id, c.id])
                        .map_err(|e| Error::internal(e.to_string()))?;
                }
            }
        }
        let old_map: HashMap<&str, (usize, &Cue)> = old
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), (i, c)))
            .collect();
        for (ord, new_c) in new.iter().enumerate() {
            match old_map.get(new_c.id.as_str()).copied() {
                Some((old_ord, old_c)) if old_ord == ord && old_c == new_c => {}
                Some((_, old_c)) if old_c == new_c => {
                    tx.prepare_cached(
                        "UPDATE cues SET ord = ?1 WHERE tl_id = ?2 AND sub_id = ?3 AND id = ?4",
                    )
                    .map_err(|e| Error::internal(e.to_string()))?
                    .execute(params![ord as i64, tl_id, sub_id, new_c.id])
                    .map_err(|e| Error::internal(e.to_string()))?;
                }
                _ => {
                    let data = serde_json::to_string(new_c).map_err(json_err)?;
                    tx.prepare_cached(
                        "INSERT OR REPLACE INTO cues \
                         (tl_id, sub_id, id, ord, start, duration, data) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .map_err(|e| Error::internal(e.to_string()))?
                    .execute(params![
                        tl_id,
                        sub_id,
                        new_c.id,
                        ord as i64,
                        new_c.start,
                        new_c.duration,
                        data,
                    ])
                    .map_err(|e| Error::internal(e.to_string()))?;
                }
            }
        }
        return Ok(());
    }
    let mut ins = tx
        .prepare_cached(
            "INSERT INTO cues (tl_id, sub_id, id, ord, start, duration, data) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (ord, new_c) in new.iter().enumerate() {
        let data = serde_json::to_string(new_c).map_err(json_err)?;
        ins.execute(params![
            tl_id,
            sub_id,
            new_c.id,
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
    tx: &Transaction<'_>,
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

fn write_blob(tx: &Transaction<'_>, raw: &[u8]) -> Result<String> {
    let hash = vidcut_project::fingerprint::digest(raw);
    let compressed = compress_bytes(raw)?;
    tx.prepare_cached("INSERT OR IGNORE INTO blobs (hash, data) VALUES (?1, ?2)")
        .map_err(|e| Error::internal(e.to_string()))?
        .execute(params![&hash, compressed])
        .map_err(|e| Error::internal(e.to_string()))?;
    Ok(hash)
}

fn store_arc_blob<T: Serialize>(
    tx: &Transaction<'_>,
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
    tx: &Transaction<'_>,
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
    tx: &Transaction<'_>,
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

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

fn is_auto_cache(v: &ClipCache) -> bool {
    *v == ClipCache::Auto
}

#[derive(Serialize)]
struct ClipRow<'a> {
    id: &'a str,
    media: &'a str,
    start: i64,
    duration: i64,
    source_in: i64,
    #[serde(skip_serializing_if = "is_zero_f64")]
    phase: f64,
    video: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: &'a Option<ClipAudio>,
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effects: &'a Option<Effects>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generator: &'a Option<Generator>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: &'a Option<Title>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    adjustment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: &'a Option<Shared<Picture>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compound: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: &'a Option<Speed>,
    #[serde(skip_serializing_if = "ClipRetime::is_project")]
    retime: ClipRetime,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: &'a Option<String>,
    #[serde(skip_serializing_if = "is_auto_cache")]
    render_cache: ClipCache,
    #[serde(skip_serializing_if = "Option::is_none")]
    link: &'a Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_at: &'a Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color_group: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    angle: &'a Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    versions: &'a Option<GradeVersions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    takes: &'a Option<Takes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera_raw: &'a Option<ClipCameraRaw>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rendered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade_modified: &'a Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sound_channels: &'a Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    markers: &'a Vec<Marker>,
}

impl<'a> ClipRow<'a> {
    fn of(c: &'a Clip) -> Self {
        Self {
            id: &c.id,
            media: &c.media,
            start: 0,
            duration: c.duration,
            source_in: c.source_in,
            phase: c.phase,
            video: c.video,
            audio: &c.audio,
            enabled: true,
            name: &c.name,
            effects: &c.effects,
            generator: &c.generator,
            title: &c.title,
            adjustment: c.adjustment,
            picture: &c.picture,
            compound: &c.compound,
            speed: &c.speed,
            retime: c.retime,
            color: &c.color,
            render_cache: c.render_cache,
            link: &c.link,
            linked_at: &c.linked_at,
            color_group: &c.color_group,
            angle: &c.angle,
            versions: &c.versions,
            takes: &c.takes,
            camera_raw: &c.camera_raw,
            rendered: c.rendered,
            grade_modified: &c.grade_modified,
            sound_channels: &c.sound_channels,
            markers: &c.markers,
        }
    }
}

fn encode_clip(
    tx: &Transaction<'_>,
    clip: &Clip,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<String> {
    if !clip_has_heavy_blobs(clip) {
        return serde_json::to_string(&ClipRow::of(clip)).map_err(json_err);
    }
    let mut light = Clip {
        start: 0,
        enabled: true,
        ..clip.clone()
    };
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
    let mut val = serde_json::to_value(&light).map_err(json_err)?;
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

fn decode_clip(
    conn: &Connection,
    path: &Path,
    raw: &str,
    frame_cache: &mut HashMap<String, Arc<Vec<[f32; 8]>>>,
    sample_cache: &mut HashMap<String, Arc<Vec<PathSample>>>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<Clip> {
    if !raw.contains("\"$blob\"") {
        return serde_json::from_str(raw).map_err(|e| {
            Error::invalid(format!("{} is not a vidcut project: {e}", path.display()))
        });
    }
    let mut val: Value = serde_json::from_str(raw)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))?;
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

pub(crate) fn gc_blobs(tx: &Transaction<'_>) -> Result<()> {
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

pub(crate) fn relativize_history(history: &mut History, dir: &Path) {
    fn map_branch(branches: &mut [vidcut_commands::steps::Branch<Entry>], dir: &Path) {
        for b in branches {
            for e in &mut b.steps {
                relativize_change(&mut e.change, dir);
            }
            map_branch(&mut b.branches, dir);
        }
    }
    for e in history.undo.iter_mut().chain(&mut history.redo) {
        relativize_change(&mut e.change, dir);
    }
    map_branch(&mut history.branches, dir);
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
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::test_support::FakeEnv;
    use vidcut_commands::Envelope;
    use vidcut_project::model::{
        ClipCache, ClipRetime, Composition, MotionPath, Node, PathSample, Pattern, Picture,
        Settings, Stabilization, Stabilized, Stabilizing, Tracker,
    };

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
        store
            .transact(|ed| {
                ed.apply(
                    Envelope::from_json(request).unwrap(),
                    &FakeEnv::default(),
                    None,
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

    fn motion_clip(id: &str, start: i64, samples: Vec<PathSample>) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration: 20,
            source_in: 0,
            phase: 0.0,
            video: true,
            audio: None,
            enabled: true,
            name: None,
            effects: None,
            generator: None,
            title: None,
            adjustment: false,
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
            compound: None,
            speed: None,
            retime: ClipRetime::Project,
            color: None,
            render_cache: ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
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
        let dir = vidcut_project::dirs::canonical(tmp.path()).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut project = fixture.editor.project().clone();
        project.media.get_mut("m1").unwrap().path = dir.join("1.mp4");
        let path = dir.join("p.vidcut");
        let store = Store::create(&path, &project).unwrap();
        let mut editor = store.load().unwrap();
        store.save(&mut editor).unwrap();
        assert_eq!(
            editor.project().media("m1").unwrap().path,
            dir.join("1.mp4")
        );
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
        let newest = store.load().unwrap().history_view(1).unwrap().undo;
        assert_eq!(newest[0].step.label, crate::editor::EXTERNAL);
    }

    #[test]
    fn a_dry_run_after_an_outside_change_leaves_the_project_file_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        add_bin(&store, "a");
        external_flip_ripple(store.path());
        let request = json!({"method": "bins.add", "params": {"path": "b"}, "dry_run": true});
        store
            .transact(|ed| {
                ed.apply(
                    Envelope::from_json(request).unwrap(),
                    &FakeEnv::default(),
                    None,
                )
            })
            .unwrap();
        assert!(store.history_db().meta().unwrap().external_dirty);
        assert!(!store.load_project().unwrap().project().settings.ripple_on);
    }

    #[test]
    fn a_non_sqlite_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        std::fs::write(&path, "{}").unwrap();
        let err = Store::open(&path).unwrap().load().err().unwrap();
        assert_eq!(err.code, vidcut_project::error::ErrorCode::InvalidEdit);
    }

    #[test]
    fn identical_motion_paths_share_one_blob_row() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let samples = sample_path();
        let mut proj = fixture.editor.project().clone();
        proj.tracks.clips_mut(0).replace(vec![
            motion_clip("c1", 0, samples.clone()),
            motion_clip("c2", 20, samples),
        ]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let (count, row_data): (i64, String) = store
            .with_conn(|c| {
                let count = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let data = c
                    .query_row("SELECT data FROM clips WHERE id = 'c1'", [], |r| r.get(0))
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
        proj.tracks.clips_mut(0).replace(vec![
            motion_clip("c1", 0, samples.clone()),
            motion_clip("c2", 20, samples),
        ]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let mut ed = store.load().unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    "CREATE TEMP TABLE written (id TEXT);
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
        ed.apply(req, &FakeEnv::default(), None).unwrap();
        store.save(&mut ed).unwrap();
        let written: Vec<String> = store
            .with_conn(|c| {
                let mut stmt = c
                    .prepare("SELECT id FROM written")
                    .map_err(|e| sqlite_err(&path, e))?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        assert_eq!(written, vec!["c1"]);
    }

    #[test]
    fn moving_a_project_file_keeps_its_history_and_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let a = vidcut_project::dirs::canonical(dir.path())
            .unwrap()
            .join("a");
        let b = vidcut_project::dirs::canonical(dir.path())
            .unwrap()
            .join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        proj.media.get_mut("m1").unwrap().path = a.join("clip.mp4");
        let path_a = a.join("p.vidcut");
        let store = Store::create(&path_a, &proj).unwrap();
        add_bin(&store, "scenes");
        store.close();
        drop(store);
        let path_b = b.join("p.vidcut");
        std::fs::rename(&path_a, &path_b).unwrap();
        let moved = Store::open(&path_b).unwrap().load().unwrap();
        assert_eq!(
            (
                moved.project().media("m1").unwrap().path.clone(),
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
        proj.tracks
            .clips_mut(0)
            .replace(vec![motion_clip("c1", 0, sample_path())]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        store
            .transact(|ed| {
                ed.apply(
                    Envelope::from_json(
                        json!({"method": "edit.delete", "params": {"clips": "c1"}}),
                    )
                    .unwrap(),
                    &FakeEnv::default(),
                    None,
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
        let loaded = store.load().unwrap();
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
        proj.tracks
            .clips_mut(0)
            .replace(vec![motion_clip("c1", 0, sample_path())]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let mut ed = store.load().unwrap();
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
        ed.apply(rename, &FakeEnv::default(), None).unwrap();
        store.save(&mut ed).unwrap();
        let blobs: i64 = store
            .with_conn(|c| {
                c.query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        let reloaded = store.load().unwrap();
        let comp = reloaded
            .project()
            .tracks
            .at(0)
            .clips
            .at(0)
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
        let mut ed = store.load().unwrap();
        store
            .with_conn(|c| {
                c.execute("UPDATE history_meta SET generation = 2 WHERE id = 1", [])
                    .map_err(|e| sqlite_err(store.path(), e))?;
                Ok(())
            })
            .unwrap();
        let add_c =
            Envelope::from_json(json!({"method": "bins.add", "params": {"path": "c"}})).unwrap();
        ed.apply(add_c, &FakeEnv::default(), None).unwrap();
        store.save(&mut ed).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(
            (loaded.history_counts(), loaded.project().bins.clone()),
            ((3, 0), vec!["a".into(), "b".into(), "c".into()])
        );
    }

    #[test]
    fn external_edit_after_moving_folder_has_no_spurious_path_diff() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_project::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir_all(&a).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        proj.media.get_mut("m1").unwrap().path = a.join("clip.mp4");
        let path_a = a.join("p.vidcut");
        let store = Store::create(&path_a, &proj).unwrap();
        store.close();
        drop(store);
        std::fs::rename(&a, &b).unwrap();
        let path_b = b.join("p.vidcut");
        external_flip_ripple(&path_b);
        let mut moved = Store::open(&path_b).unwrap().load().unwrap();
        let undo =
            Envelope::from_json(json!({"method": "history.undo", "params": {"steps": 1}})).unwrap();
        moved.apply(undo, &FakeEnv::default(), None).unwrap();
        assert_eq!(
            (
                moved.project().settings.ripple_on,
                moved.project().media("m1").unwrap().path.clone()
            ),
            (true, b.join("clip.mp4"))
        );
    }

    #[test]
    fn undoing_media_relink_after_moving_folder_uses_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_project::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir_all(&a).unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        proj.media.get_mut("m1").unwrap().path = a.join("clip.mp4");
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
        store.transact(|ed| ed.apply(relink, &env, None)).unwrap();
        store.close();
        drop(store);
        std::fs::rename(&a, &b).unwrap();
        let mut moved = Store::open(&b.join("p.vidcut")).unwrap().load().unwrap();
        let undo =
            Envelope::from_json(json!({"method": "history.undo", "params": {"steps": 1}})).unwrap();
        moved.apply(undo, &FakeEnv::default(), None).unwrap();
        assert_eq!(
            moved.project().media("m1").unwrap().path,
            b.join("clip.mp4")
        );
    }

    #[test]
    fn lut_paths_in_change_relativize_and_resolve_across_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_project::dirs::canonical(dir.path()).unwrap();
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
        let mut clip = motion_clip("c1", 0, Vec::new());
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
        proj.tracks.clips_mut(0).replace(vec![clip]);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();
        let (blobs, raw_clip): (i64, String) = store
            .with_conn(|c| {
                let blobs = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let raw = c
                    .query_row("SELECT data FROM clips WHERE id = 'c1'", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok((blobs, raw))
            })
            .unwrap();
        let loaded = store.load().unwrap();
        let frames = &loaded
            .project()
            .tracks
            .at(0)
            .clips
            .at(0)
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
        assert_eq!(store.load().unwrap().project().bins, vec!["remote-bin"]);
    }

    #[test]
    fn registers_persist_without_marking_external_dirty_and_reset_on_replace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let project = Project::new(Settings::default());
        let store = Store::create(&path, &project).unwrap();
        let reg = vidcut_edit::registers::Register {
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
            vidcut_edit::registers::empty_slots()
        );
    }

    #[test]
    fn unreadable_project_register_does_not_hide_others_and_can_be_cleared() {
        use vidcut_edit::registers::Slot;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &Project::new(Settings::default())).unwrap();
        let reg = vidcut_edit::registers::Register {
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

    fn plain_clip(id: &str, start: i64) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration: 20,
            source_in: start,
            video: true,
            enabled: true,
            ..Clip::default()
        }
    }

    fn tr(id: &str, from: Option<&str>, to: Option<&str>, before: i64) -> Transition {
        Transition {
            id: id.into(),
            from: from.map(Into::into),
            to: to.map(Into::into),
            before,
            after: before,
            otio: serde_json::json!({}).into(),
        }
    }

    #[test]
    fn normalized_transitions_sync_handles_insert_modify_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(4.0, true)]);
        let mut proj = fixture.editor.project().clone();
        proj.tracks.clips_mut(0).replace(vec![
            plain_clip("c1", 0),
            plain_clip("c2", 20),
            plain_clip("c3", 40),
            plain_clip("c4", 60),
        ]);
        let initial = Transitions::from(vec![
            tr("t1", Some("c1"), Some("c2"), 4),
            tr("t2", Some("c2"), Some("c3"), 6),
            tr("t3", Some("c3"), Some("c4"), 8),
        ]);
        proj.tracks.track_mut(0).transitions = initial.clone();
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();

        let next = Transitions::from(vec![
            tr("t2", Some("c2"), Some("c3"), 10),
            tr("tm", Some("c2"), None, 5),
            tr("t3", Some("c3"), Some("c4"), 8),
        ]);
        store
            .with_conn(|c| {
                let tx = c.transaction().unwrap();
                sync_transitions(&tx, "t:t1", "V1", Some(&initial), &next)?;
                tx.commit().unwrap();
                Ok(())
            })
            .unwrap();

        let loaded = store.load().unwrap();
        let got = &loaded.project().tracks.at(0).head.transitions[..];
        assert_eq!(got, &next[..]);
    }

    #[test]
    fn bulk_clip_enabled_toggle_and_undo_skips_json_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(10.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let clips: Vec<Clip> = (0..12)
            .map(|i| plain_clip(&format!("c{}", i + 1), i as i64 * 20))
            .collect();
        let ids: Vec<String> = clips.iter().map(|c| c.id.clone()).collect();
        proj.tracks.clips_mut(0).replace(clips);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();

        let (mut editor, mut writer) = store.open_live(1).unwrap();
        writer
            .store
            .with_conn(|c| {
                c.execute_batch(
                    "CREATE TEMP TABLE data_writes (id TEXT);
                     CREATE TEMP TRIGGER tr_clip_any_ins AFTER INSERT ON clips
                     BEGIN INSERT INTO data_writes VALUES (NEW.id); END;
                     CREATE TEMP TRIGGER tr_clip_any_upd AFTER UPDATE ON clips
                     BEGIN INSERT INTO data_writes VALUES (NEW.id); END;",
                )
                .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();

        let toggle = Envelope::from_json(
            json!({"method": "clip.set", "params": {"clips": ids, "enabled": false}}),
        )
        .unwrap();
        editor.apply(toggle, &FakeEnv::default(), None).unwrap();
        let (batch, _) = editor.save_batch_from(0).unwrap();
        let commit = writer.save_batch(&batch).unwrap().unwrap();
        editor.apply_save_commit(&store, commit);

        let rewrites: i64 = writer
            .store
            .with_conn(|c| {
                c.query_row("SELECT COUNT(*) FROM data_writes", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))
            })
            .unwrap();
        assert_eq!(rewrites, 0);
        let disabled: Vec<bool> = store
            .load()
            .unwrap()
            .project()
            .tracks
            .at(0)
            .clips
            .iter()
            .map(|c| c.enabled)
            .collect();
        assert_eq!(disabled, vec![false; 12]);

        let undo = Envelope::from_json(json!({"method": "history.undo", "params": {}})).unwrap();
        editor.apply(undo, &FakeEnv::default(), None).unwrap();
        let (batch, _) = editor.save_batch_from(0).unwrap();
        let commit = writer.save_batch(&batch).unwrap().unwrap();
        editor.apply_save_commit(&store, commit);

        let enabled: Vec<bool> = store
            .load()
            .unwrap()
            .project()
            .tracks
            .at(0)
            .clips
            .iter()
            .map(|c| c.enabled)
            .collect();
        assert_eq!(enabled, vec![true; 12]);
        writer.close();
    }

    #[test]
    fn bulk_uniform_start_shift_mixed_with_delete_and_upsert_preserves_clips() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = crate::test_support::Fixture::new(&[(20.0, true)]);
        let mut proj = fixture.editor.project().clone();
        let clips: Vec<Clip> = (0..12)
            .map(|i| plain_clip(&format!("c{}", i + 1), i as i64 * 20))
            .collect();
        proj.tracks.clips_mut(0).replace(clips);
        let path = dir.path().join("p.vidcut");
        let store = Store::create(&path, &proj).unwrap();

        let (mut editor, mut writer) = store.open_live(1).unwrap();
        let del =
            Envelope::from_json(json!({"method": "edit.delete", "params": {"clips": ["c2"]}}))
                .unwrap();
        editor.apply(del, &FakeEnv::default(), None).unwrap();
        let color = Envelope::from_json(
            json!({"method": "clip.set", "params": {"clips": ["c1"], "color": "teal"}}),
        )
        .unwrap();
        editor.apply(color, &FakeEnv::default(), None).unwrap();

        let (batch, _) = editor.save_batch_from(0).unwrap();
        let commit = writer.save_batch(&batch).unwrap().unwrap();
        editor.apply_save_commit(&store, commit);
        writer.close();

        let reloaded = store.load().unwrap();
        let row = reloaded.project().tracks.at(0).clips;
        let starts: Vec<(&str, i64)> = row.iter().map(|c| (c.id.as_str(), c.start)).collect();
        let expected: Vec<(&str, i64)> = vec![
            ("c1", 0),
            ("c3", 20),
            ("c4", 40),
            ("c5", 60),
            ("c6", 80),
            ("c7", 100),
            ("c8", 120),
            ("c9", 140),
            ("c10", 160),
            ("c11", 180),
            ("c12", 200),
        ];
        assert_eq!(starts, expected);
        assert_eq!(row.at(0).color.as_deref(), Some("teal"));
    }

    #[test]
    fn live_writer_detects_external_conflict_and_store_rev_handles_replace() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        let (mut editor, mut writer) = store.open_live(1).unwrap();
        let add_a =
            Envelope::from_json(json!({"method": "bins.add", "params": {"path": "a"}})).unwrap();
        editor.apply(add_a, &FakeEnv::default(), None).unwrap();
        let (batch, _) = editor.save_batch_from(0).unwrap();

        let ext = Store::open(store.path()).unwrap();
        add_bin(&ext, "ext");
        assert!(writer.save_batch(&batch).unwrap().is_none());
        assert_eq!(store.load().unwrap().project().bins, vec!["ext"]);
        writer.close();
        ext.close();
        store.close();

        let rev_before = store.rev().unwrap();
        #[cfg(not(unix))]
        store.close();
        let replacement = Project::new(Settings::default());
        let _ = Store::replace(store.path(), &replacement).unwrap();
        assert_eq!(store.rev().unwrap(), 0);
        assert!(rev_before > 0);
    }

    #[test]
    fn in_flight_commit_before_apply_save_commit_does_not_double_count_steps_or_undo() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_in(dir.path());
        let (mut editor, mut writer) = store.open_live(1).unwrap();
        let add_a =
            Envelope::from_json(json!({"method": "bins.add", "params": {"path": "a"}})).unwrap();
        editor.apply(add_a, &FakeEnv::default(), None).unwrap();
        let (batch1, _) = editor.save_batch_from(0).unwrap();
        let _commit1 = writer.save_batch(&batch1).unwrap().unwrap();

        let add_b =
            Envelope::from_json(json!({"method": "bins.add", "params": {"path": "b"}})).unwrap();
        editor.apply(add_b, &FakeEnv::default(), None).unwrap();
        assert_eq!(editor.project().bins, vec!["a", "b"]);
        assert_eq!(
            editor
                .history_steps(&mut crate::StepsCache::default())
                .unwrap()
                .done,
            2
        );

        let undo =
            Envelope::from_json(json!({"method": "history.undo", "params": {"steps": 1}})).unwrap();
        editor
            .apply(undo.clone(), &FakeEnv::default(), None)
            .unwrap();
        editor.apply(undo, &FakeEnv::default(), None).unwrap();
        assert!(editor.project().bins.is_empty());
        assert_eq!(
            editor
                .history_steps(&mut crate::StepsCache::default())
                .unwrap()
                .done,
            0
        );
    }
}
