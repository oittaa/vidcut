use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockResult, Weak};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::history::{self, HistoryDb, compress_bytes, decompress_bytes};
use crate::lock::{Ownership, ProjectLock, TurnGuard, sidecar};
use vidcut_base::error::{Error, Result};
use vidcut_base::lru::Lru;
use vidcut_commands::history::{
    Added, HistoryMeta, HistoryStore, Moved, ProjectChange, WriteSlice,
};
use vidcut_commands::project_diff::ProjectDiff;
use vidcut_project::model::{
    Album, AlphaMode, Bus, BusId, BusOrTrack, Canvas, ChosenWords, Clip, ClipAudio, ClipCache,
    ClipFilter, ClipId, ClipRetime, ClipSource, ColorGroup, ColorGroupId, ColorSpace, Compound,
    Copied, Cue, CueWord, Draft, Duck, Effects, FontFile, Grade, GradeVersion, GradeVersions,
    ImageSequence, Kept, KeptCompound, Marker, Marks, Matte, Media, MediaId, MediaInfo, MediaPool,
    MediaUpscale, Memory, NextIds, OpenCompound, PathSample, Picture, Place, Project, Proxy,
    RenderJob, RenderRange, Settings, SharedNode, Sheet, Speakers, Speed, Still, Subclip,
    SubtitleFile, SubtitleStyle, SubtitleTrack, SubtitleTrackId, Subtitles, SyncGroup, Takes,
    TapeMarks, Timed, Timeline, TimelineId, Tool, Track, TrackDynamics, TrackId, TrackKind,
    TrackView, Tracks, Transition, VcaId, VoiceIsolation,
};
use vidcut_project::shared::{Shared, SharedVec};
use vidcut_system::dirs::windows_absolute;

const APP_ID: i32 = 0x5643_5554;
const SCHEMA_VERSION: i32 = 3;
const BLOB_MIN_SAMPLES: usize = 16;
const BLOB_HASHES_KEPT: usize = 512;
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

enum BlobWeak {
    Samples(Weak<Vec<PathSample>>),
    Frames(Weak<Vec<[f32; 8]>>),
}

type BlobHashCache = Mutex<Lru<usize, (BlobWeak, String), BLOB_HASHES_KEPT>>;

const SCHEMA: &str = "\
PRAGMA page_size = 4096;
PRAGMA application_id = 1447253332;
PRAGMA user_version = 3;
CREATE TABLE meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    rev INTEGER NOT NULL,
    edited INTEGER,
    body BLOB NOT NULL
);
CREATE TABLE media (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE timelines (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    fps_num INTEGER NOT NULL,
    fps_den INTEGER NOT NULL,
    drop_frame INTEGER NOT NULL,
    start_tc INTEGER NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE tracks (
    owner INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    name TEXT,
    locked INTEGER NOT NULL,
    muted INTEGER NOT NULL,
    solo INTEGER NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE clips (
    owner INTEGER NOT NULL,
    id INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    layer INTEGER NOT NULL,
    start INTEGER NOT NULL,
    duration INTEGER NOT NULL,
    source_in INTEGER NOT NULL,
    video INTEGER NOT NULL,
    enabled INTEGER NOT NULL,
    rendered INTEGER NOT NULL,
    media_id INTEGER,
    body BLOB NOT NULL,
    PRIMARY KEY (owner, id)
);
CREATE TABLE subtitles (
    tl_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    name TEXT,
    language TEXT,
    shown INTEGER NOT NULL,
    destination INTEGER NOT NULL,
    locked INTEGER NOT NULL,
    style BLOB NOT NULL,
    PRIMARY KEY (tl_id, id)
);
CREATE TABLE cues (
    tl_id INTEGER NOT NULL,
    sub_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    start INTEGER NOT NULL,
    duration INTEGER NOT NULL,
    text TEXT NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (tl_id, sub_id, id)
);
CREATE TABLE compounds (
    id INTEGER PRIMARY KEY,
    ord INTEGER NOT NULL,
    name TEXT NOT NULL,
    bin TEXT NOT NULL,
    removed INTEGER NOT NULL,
    sequence_id TEXT NOT NULL,
    fps_num INTEGER NOT NULL,
    fps_den INTEGER NOT NULL,
    drop_frame INTEGER NOT NULL,
    start_tc INTEGER NOT NULL,
    frames INTEGER NOT NULL,
    multicam INTEGER NOT NULL,
    body BLOB NOT NULL
);
CREATE TABLE blobs (
    hash TEXT PRIMARY KEY,
    data BLOB NOT NULL
);
CREATE TABLE registers (
    slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 1 AND 5),
    body BLOB NOT NULL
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
    base BLOB
);
CREATE TABLE history_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind INTEGER NOT NULL,
    at_pos INTEGER,
    step_id INTEGER,
    label TEXT,
    step_meta BLOB,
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
    ownership: Ownership,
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
            ownership: self.ownership.cloned_for_store(),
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
struct MediaRow<'a> {
    info: Cow<'a, MediaInfo>,
    marks: Cow<'a, Marks>,
    sequence: Cow<'a, Option<ImageSequence>>,
    still_secs: Option<f64>,
    proxy: Cow<'a, Option<Proxy>>,
    color: Cow<'a, Option<String>>,
    flags: Cow<'a, [String]>,
    camera: Cow<'a, Option<String>>,
    reel: Cow<'a, Option<String>>,
    created: Cow<'a, Option<String>>,
    scene: Cow<'a, Option<String>>,
    shot: Cow<'a, Option<String>>,
    take: Cow<'a, Option<String>>,
    comment: Cow<'a, Option<String>>,
    fingerprint: Cow<'a, Option<String>>,
    color_space: ColorSpace,
    input_lut: Cow<'a, Option<PathBuf>>,
    alpha_mode: AlphaMode,
    upscale: MediaUpscale,
    left_out: Cow<'a, [(i64, i64)]>,
    words: Cow<'a, [ChosenWords]>,
    subtitles: Cow<'a, Option<SubtitleFile>>,
    font: Cow<'a, Option<FontFile>>,
    subclip: Option<Subclip>,
    markers: Cow<'a, [Marker]>,
    removed: bool,
    matte: Cow<'a, Option<Matte>>,
    remote_versions: Cow<'a, [Copied<GradeVersion>]>,
}

impl<'a> MediaRow<'a> {
    fn of(m: &'a Media) -> Self {
        let Media {
            id: _,
            path: _,
            name: _,
            size: _,
            mtime_ns: _,
            info,
            marks,
            bin: _,
            sequence,
            still_secs,
            proxy,
            color,
            flags,
            camera,
            reel,
            created,
            scene,
            shot,
            take,
            comment,
            fingerprint,
            color_space,
            input_lut,
            alpha_mode,
            upscale,
            left_out,
            words,
            subtitles,
            font,
            subclip,
            markers,
            removed,
            matte,
            remote_versions,
        } = m;
        Self {
            info: Cow::Borrowed(info),
            marks: Cow::Borrowed(marks),
            sequence: Cow::Borrowed(sequence),
            still_secs: *still_secs,
            proxy: Cow::Borrowed(proxy),
            color: Cow::Borrowed(color),
            flags: Cow::Borrowed(flags.as_slice()),
            camera: Cow::Borrowed(camera),
            reel: Cow::Borrowed(reel),
            created: Cow::Borrowed(created),
            scene: Cow::Borrowed(scene),
            shot: Cow::Borrowed(shot),
            take: Cow::Borrowed(take),
            comment: Cow::Borrowed(comment),
            fingerprint: Cow::Borrowed(fingerprint),
            color_space: *color_space,
            input_lut: Cow::Borrowed(input_lut),
            alpha_mode: *alpha_mode,
            upscale: *upscale,
            left_out: Cow::Borrowed(left_out.as_slice()),
            words: Cow::Borrowed(words.as_slice()),
            subtitles: Cow::Borrowed(subtitles),
            font: Cow::Borrowed(font),
            subclip: *subclip,
            markers: Cow::Borrowed(markers.as_slice()),
            removed: *removed,
            matte: Cow::Borrowed(matte),
            remote_versions: Cow::Borrowed(remote_versions.as_slice()),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TimelineRow<'a> {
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
            id: _,
            name: _,
            bin: _,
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
                    fps: _,
                    drop_frame: _,
                    start_tc: _,
                    tracks: _,
                    marks,
                    markers,
                },
            subtitles: _,
        } = t;
        Self {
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
    marks: Cow<'a, Marks>,
    markers: Cow<'a, [Marker]>,
    kept_otio: Cow<'a, Option<Kept>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Cow<'a, Option<KeptCompound>>,
    #[serde(
        default,
        skip_serializing_if = "vidcut_project::model::MulticamAudio::is_source"
    )]
    multicam_audio: vidcut_project::model::MulticamAudio,
}

impl<'a> CompoundRow<'a> {
    fn of(k: &'a Compound) -> Self {
        let Compound {
            id: _,
            name: _,
            bin: _,
            removed: _,
            sequence_id: _,
            frames: _,
            sheet:
                Sheet {
                    fps: _,
                    drop_frame: _,
                    start_tc: _,
                    tracks: _,
                    marks,
                    markers,
                },
            kept_otio,
            kept,
            multicam: _,
            multicam_audio,
        } = k;
        Self {
            marks: Cow::Borrowed(marks),
            markers: Cow::Borrowed(markers.as_slice()),
            kept_otio: Cow::Borrowed(kept_otio),
            kept: Cow::Borrowed(kept),
            multicam_audio: *multicam_audio,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TrackRow<'a> {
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
            kind: _,
            clips: _,
            layers: _,
            locked: _,
            muted: _,
            solo: _,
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
            name: _,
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
struct ClipRow<'a> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Cow<'a, ClipSource>>,
    phase: f64,
    audio: Cow<'a, Option<ClipAudio>>,
    name: Cow<'a, Option<String>>,
    effects: Cow<'a, Option<Effects>>,
    picture: Cow<'a, Option<Shared<Picture>>>,
    speed: Cow<'a, Option<Speed>>,
    retime: ClipRetime,
    color: Cow<'a, Option<String>>,
    render_cache: ClipCache,
    link: Option<u32>,
    linked_at: Option<i64>,
    color_group: Option<ColorGroupId>,
    versions: Cow<'a, Option<GradeVersions>>,
    takes: Cow<'a, Option<Takes>>,
    camera_raw: Cow<'a, Option<vidcut_project::camera_raw::ClipCameraRaw>>,
    grade_modified: Option<u64>,
    sound_channels: Cow<'a, [u32]>,
    markers: Cow<'a, [Marker]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stab_blob: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sample_blobs: Vec<(usize, usize, String)>,
}

impl<'a> ClipRow<'a> {
    fn of(
        clip: &'a Clip,
        picture: Cow<'a, Option<Shared<Picture>>>,
        stab_blob: Option<String>,
        sample_blobs: Vec<(usize, usize, String)>,
    ) -> Self {
        let Clip {
            id: _,
            source,
            duration: _,
            source_in: _,
            phase,
            video: _,
            audio,
            enabled: _,
            name,
            effects,
            picture: _,
            speed,
            retime,
            color,
            render_cache,
            link,
            linked_at,
            color_group,
            versions,
            takes,
            camera_raw,
            rendered: _,
            grade_modified,
            sound_channels,
            markers,
        } = clip;
        let source = match source {
            ClipSource::Media(_) => None,
            other => Some(Cow::Borrowed(other)),
        };
        Self {
            source,
            phase: *phase,
            audio: Cow::Borrowed(audio),
            name: Cow::Borrowed(name),
            effects: Cow::Borrowed(effects),
            picture,
            speed: Cow::Borrowed(speed),
            retime: *retime,
            color: Cow::Borrowed(color),
            render_cache: *render_cache,
            link: *link,
            linked_at: *linked_at,
            color_group: *color_group,
            versions: Cow::Borrowed(versions),
            takes: Cow::Borrowed(takes),
            camera_raw: Cow::Borrowed(camera_raw),
            grade_modified: *grade_modified,
            sound_channels: Cow::Borrowed(sound_channels.as_slice()),
            markers: Cow::Borrowed(markers.as_slice()),
            stab_blob,
            sample_blobs,
        }
    }
}

#[derive(Deserialize)]
struct ClipBlobRefs {
    #[serde(default)]
    stab_blob: Option<String>,
    #[serde(default)]
    sample_blobs: Vec<(usize, usize, String)>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct CueRow<'a> {
    place: Place,
    words: Cow<'a, [CueWord]>,
    speaker: Cow<'a, Option<String>>,
    color: Cow<'a, Option<String>>,
    style: Cow<'a, Option<SubtitleStyle>>,
    picture: Cow<'a, Option<Shared<Picture>>>,
}

impl<'a> CueRow<'a> {
    fn of(c: &'a Cue) -> Self {
        let Cue {
            id: _,
            start: _,
            duration: _,
            text: _,
            place,
            words,
            speaker,
            color,
            style,
            picture,
        } = c;
        Self {
            place: *place,
            words: Cow::Borrowed(words.as_slice()),
            speaker: Cow::Borrowed(speaker),
            color: Cow::Borrowed(color),
            style: Cow::Borrowed(style),
            picture: Cow::Borrowed(picture),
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

fn mp_enc<T: Serialize + ?Sized>(v: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(v).map_err(|e| Error::internal(e.to_string()))
}

fn mp_dec<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes)
        .map_err(|e| Error::invalid(format!("{} is not a vidcut project: {e}", path.display())))
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

fn canonical_project(path: &Path) -> Result<PathBuf> {
    vidcut_system::dirs::canonical(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::not_found(format!("no project file {}", path.display()))
        } else {
            io(path, e)
        }
    })
}

fn canonical_target(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| io(path, e))?;
    let dir = vidcut_system::dirs::canonical(parent).map_err(|e| io(path, e))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::invalid(format!("{} has no file name", path.display())))?;
    Ok(dir.join(name))
}

impl Store {
    pub fn create(path: &Path, project: &Project) -> Result<Self> {
        let target = canonical_target(path)?;
        let _turn = ProjectLock::turn(&target, BUSY_TIMEOUT, false)?;
        if target.exists() {
            return Err(Error::invalid(format!("{} already exists", path.display())));
        }
        Self::replace_locked(path, &target, project)?;
        drop(_turn);
        Self::open(path)
    }

    pub fn replace(path: &Path, project: &Project) -> Result<Self> {
        let target = canonical_target(path)?;
        let _turn = ProjectLock::turn(&target, BUSY_TIMEOUT, false)?;
        Self::replace_locked(path, &target, project)?;
        drop(_turn);
        Self::open(path)
    }

    fn replace_locked(path: &Path, target: &Path, project: &Project) -> Result<()> {
        let dir = target.parent().unwrap_or(Path::new("."));
        let (temp, handle) = vidcut_system::temp::file(target).map_err(|e| io(path, e))?;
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
            sync_project(&tx, dir, None, project, None)?;
            let mut rel = project.clone();
            relativize_project(&mut rel, dir);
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
        let _ = std::fs::remove_file(sidecar(target, "-wal"));
        let _ = std::fs::remove_file(sidecar(target, "-shm"));
        temp.keep(target).map_err(|e| io(path, e))?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let path = canonical_project(path)?;
        Ok(Self {
            path,
            conn: Mutex::new(None),
            blob_hashes: Mutex::new(Lru::new()),
            ownership: Ownership::turn(),
        })
    }

    pub(crate) fn open_owned(path: &Path) -> Result<Self> {
        let path = canonical_project(path)?;
        let lock = ProjectLock::window(&path, BUSY_TIMEOUT)?;
        Ok(Self {
            path,
            conn: Mutex::new(None),
            blob_hashes: Mutex::new(Lru::new()),
            ownership: Ownership::owned(lock),
        })
    }

    fn acquire_turn(&self, read_only: bool) -> Result<TurnGuard> {
        self.ownership
            .acquire_turn(&self.path, BUSY_TIMEOUT, read_only)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("/"))
    }

    fn history_db(&self) -> HistoryDb {
        HistoryDb::new(self.path.clone(), self.ownership.share())
    }

    pub fn close(&self) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut conn) = guard.take() {
            if let Ok(_turn) = self.ownership.try_acquire_turn(&self.path, false) {
                if let Ok(tx) =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    && gc_blobs(&tx).is_ok()
                {
                    let _ = tx.commit();
                }
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
            drop(conn);
        }
        drop(guard);
        self.ownership.release();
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
        let _turn = self.acquire_turn(false)?;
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
        let _turn = self.acquire_turn(true)?;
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
        let _turn = self.acquire_turn(true)?;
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
        let _turn = self.acquire_turn(false)?;
        let db = self.history_db();
        let meta = db.meta()?;
        Ok((Arc::new(db), meta))
    }

    pub fn transact<T>(&self, f: impl FnOnce(Loaded) -> Result<(T, Option<Commit>)>) -> Result<T> {
        let (out, compact) = {
            let _turn = self.acquire_turn(false)?;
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
        let _turn = self.acquire_turn(false)?;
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
        let _turn = self.acquire_turn(false)?;
        self.with_conn(|conn| {
            read_tx(conn, &self.path, |tx| {
                let mut slots = vidcut_commands::registers::empty_slots();
                let mut stmt = tx
                    .prepare_cached("SELECT slot, body FROM registers ORDER BY slot ASC")
                    .map_err(|e| sqlite_err(&self.path, e))?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
                    .map_err(|e| sqlite_err(&self.path, e))?;
                for row in rows {
                    let (slot, body) = row.map_err(|e| sqlite_err(&self.path, e))?;
                    if let Ok(slot_u8) = u8::try_from(slot)
                        && let Ok(idx) = vidcut_commands::registers::check_slot(slot_u8)
                    {
                        slots[idx] = match rmp_serde::from_slice(&body) {
                            Ok(reg) => vidcut_commands::registers::Slot::Filled(reg),
                            Err(e) => vidcut_commands::registers::Slot::Unreadable(e.to_string()),
                        };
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
        let _turn = self.acquire_turn(false)?;
        self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| sqlite_err(&self.path, e))?;
            match reg {
                Some(r) => {
                    let body = mp_enc(r)?;
                    tx.execute(
                        "INSERT OR REPLACE INTO registers (slot, body) VALUES (?1, ?2)",
                        params![i64::from(slot), body],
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
    let wrong =
        |e: String| Error::invalid(format!("{} is not a vidcut project: {e}", path.display()));
    let (rev, edited, meta_body): (u64, Option<u64>, Vec<u8>) = conn
        .query_row("SELECT rev, edited, body FROM meta WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| wrong(e.to_string()))?;
    let meta: MetaRow = mp_dec(path, &meta_body)?;

    let media = {
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, path, name, bin, size, mtime_ns, body FROM media ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        let mut out = MediaPool::default();
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let id: MediaId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let path_s: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let name: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let bin: String = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let size: u64 = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let mtime_ns: i64 = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let body: Vec<u8> = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let mr: MediaRow = mp_dec(path, &body)?;
            let m = Media {
                id,
                path: PathBuf::from(path_s),
                name,
                size,
                mtime_ns,
                info: mr.info.into_owned(),
                marks: mr.marks.into_owned(),
                bin,
                sequence: mr.sequence.into_owned(),
                still_secs: mr.still_secs,
                proxy: mr.proxy.into_owned(),
                color: mr.color.into_owned(),
                flags: mr.flags.into_owned(),
                camera: mr.camera.into_owned(),
                reel: mr.reel.into_owned(),
                created: mr.created.into_owned(),
                scene: mr.scene.into_owned(),
                shot: mr.shot.into_owned(),
                take: mr.take.into_owned(),
                comment: mr.comment.into_owned(),
                fingerprint: mr.fingerprint.into_owned(),
                color_space: mr.color_space,
                input_lut: mr.input_lut.into_owned(),
                alpha_mode: mr.alpha_mode,
                upscale: mr.upscale,
                left_out: mr.left_out.into_owned(),
                words: mr.words.into_owned(),
                subtitles: mr.subtitles.into_owned(),
                font: mr.font.into_owned(),
                subclip: mr.subclip,
                markers: mr.markers.into_owned(),
                removed: mr.removed,
                matte: mr.matte.into_owned(),
                remote_versions: mr.remote_versions.into_owned(),
            };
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
                "SELECT owner, id, track_id, layer, start, duration, source_in, video, enabled, rendered, media_id, body FROM clips ORDER BY start ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: ClipId = from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let track_id: TrackId = from_sql_id(path, r.get(2).map_err(|e| sqlite_err(path, e))?)?;
            let layer: usize = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let start: i64 = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let duration: i64 = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let source_in: i64 = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let video: bool = r.get(7).map_err(|e| sqlite_err(path, e))?;
            let enabled: bool = r.get(8).map_err(|e| sqlite_err(path, e))?;
            let rendered: bool = r.get(9).map_err(|e| sqlite_err(path, e))?;
            let media_id_raw: Option<u64> = r.get(10).map_err(|e| sqlite_err(path, e))?;
            let media_id: Option<MediaId> =
                media_id_raw.map(|n| from_sql_id(path, n)).transpose()?;
            let body: Vec<u8> = r.get(11).map_err(|e| sqlite_err(path, e))?;
            let clip = decode_clip(
                conn,
                path,
                ClipCols {
                    id,
                    duration,
                    source_in,
                    video,
                    enabled,
                    rendered,
                    media_id,
                },
                &body,
                &mut frame_cache,
                &mut sample_cache,
                blob_hashes,
            )?;
            clips_by
                .entry((owner, track_id, layer))
                .or_default()
                .push(Timed { start, clip });
        }
    }

    let mut tracks_by: HashMap<TimelineId, Tracks> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached(
                "SELECT owner, id, kind, name, locked, muted, solo, body FROM tracks ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let owner: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: TrackId = from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let kind = match r.get::<_, i64>(2).map_err(|e| sqlite_err(path, e))? {
                0 => TrackKind::Video,
                1 => TrackKind::Audio,
                k => return Err(wrong(format!("invalid track kind {k}"))),
            };
            let name: Option<String> = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let locked: bool = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let muted: bool = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let solo: bool = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let body: Vec<u8> = r.get(7).map_err(|e| sqlite_err(path, e))?;
            let tr: TrackRow = mp_dec(path, &body)?;
            let clips = clips_by.remove(&(owner, id, 0)).unwrap_or_default();
            let mut layers = Vec::new();
            while let Some(l) = clips_by.remove(&(owner, id, layers.len() + 1)) {
                layers.push(l.into());
            }
            tracks_by.entry(owner).or_default().push(Track {
                id,
                kind,
                clips: clips.into(),
                layers,
                locked,
                muted,
                solo,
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
                name,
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
            .prepare_cached(
                "SELECT tl_id, sub_id, id, start, duration, text, body FROM cues ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let sub_id: SubtitleTrackId =
                from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let id = from_sql_id(path, r.get(2).map_err(|e| sqlite_err(path, e))?)?;
            let start: i64 = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let duration: i64 = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let text: String = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let body: Vec<u8> = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let cr: CueRow = mp_dec(path, &body)?;
            cues_by.entry((tl_id, sub_id)).or_default().push(Cue {
                id,
                start,
                duration,
                text,
                place: cr.place,
                words: cr.words.into_owned(),
                speaker: cr.speaker.into_owned(),
                color: cr.color.into_owned(),
                style: cr.style.into_owned(),
                picture: cr.picture.into_owned(),
            });
        }
    }

    let mut subs_by: HashMap<TimelineId, Subtitles> = HashMap::new();
    {
        let mut stmt = conn
            .prepare_cached(
                "SELECT tl_id, id, name, language, shown, destination, locked, style FROM subtitles ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let tl_id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let id: SubtitleTrackId =
                from_sql_id(path, r.get(1).map_err(|e| sqlite_err(path, e))?)?;
            let name: Option<String> = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let language: Option<String> = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let shown: bool = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let destination: bool = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let locked: bool = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let style_bytes: Vec<u8> = r.get(7).map_err(|e| sqlite_err(path, e))?;
            let style: SubtitleStyle = mp_dec(path, &style_bytes)?;
            let cues = cues_by.remove(&(tl_id, id)).unwrap_or_default();
            subs_by.entry(tl_id).or_default().push(SubtitleTrack {
                id,
                name,
                language,
                shown,
                destination,
                locked,
                style,
                cues: cues.into(),
            });
        }
    }

    let timelines: Vec<Timeline> = {
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, name, bin, fps_num, fps_den, drop_frame, start_tc, body FROM timelines ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let name: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let bin: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let fps_num: i64 = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let fps_den: i64 = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let fps = vidcut_project::time::Rational::new(fps_num, fps_den)
                .map_err(|e| wrong(e.to_string()))?;
            let drop_frame: bool = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let start_tc: i64 = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let body: Vec<u8> = r.get(7).map_err(|e| sqlite_err(path, e))?;
            let tr: TimelineRow = mp_dec(path, &body)?;
            let tracks = tracks_by.remove(&id).unwrap_or_default();
            let subtitles = subs_by.remove(&id).unwrap_or_default();
            out.push(Timeline {
                id,
                name,
                bin,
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
                    fps,
                    drop_frame,
                    start_tc,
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
            .prepare_cached(
                "SELECT id, name, bin, removed, sequence_id, fps_num, fps_den, drop_frame, start_tc, frames, multicam, body FROM compounds ORDER BY ord ASC",
            )
            .map_err(|e| sqlite_err(path, e))?;
        let mut rows = stmt.query([]).map_err(|e| sqlite_err(path, e))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(|e| sqlite_err(path, e))? {
            let id: TimelineId = from_sql_id(path, r.get(0).map_err(|e| sqlite_err(path, e))?)?;
            let name: String = r.get(1).map_err(|e| sqlite_err(path, e))?;
            let bin: String = r.get(2).map_err(|e| sqlite_err(path, e))?;
            let removed: bool = r.get(3).map_err(|e| sqlite_err(path, e))?;
            let sequence_id: String = r.get(4).map_err(|e| sqlite_err(path, e))?;
            let fps_num: i64 = r.get(5).map_err(|e| sqlite_err(path, e))?;
            let fps_den: i64 = r.get(6).map_err(|e| sqlite_err(path, e))?;
            let fps = vidcut_project::time::Rational::new(fps_num, fps_den)
                .map_err(|e| wrong(e.to_string()))?;
            let drop_frame: bool = r.get(7).map_err(|e| sqlite_err(path, e))?;
            let start_tc: i64 = r.get(8).map_err(|e| sqlite_err(path, e))?;
            let frames: i64 = r.get(9).map_err(|e| sqlite_err(path, e))?;
            let multicam: bool = r.get(10).map_err(|e| sqlite_err(path, e))?;
            let body: Vec<u8> = r.get(11).map_err(|e| sqlite_err(path, e))?;
            let kr: CompoundRow = mp_dec(path, &body)?;
            let tracks = tracks_by.remove(&id).unwrap_or_default();
            out.push(Compound {
                id,
                name,
                bin,
                removed,
                sequence_id,
                frames,
                sheet: Sheet {
                    fps,
                    drop_frame,
                    start_tc,
                    tracks,
                    marks: kr.marks.into_owned(),
                    markers: kr.markers.into_owned().into(),
                },
                kept_otio: kr.kept_otio.into_owned(),
                kept: kr.kept.into_owned(),
                multicam,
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
        let body = mp_enc(&row)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (id, rev, edited, body) VALUES (1, ?1, ?2, ?3)",
            params![new.rev, new.edited, body],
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
    let write_row = |ins: &mut rusqlite::Statement<'_>, ord: usize, m: &Media| -> Result<()> {
        let mut rel_path = m.path.clone();
        relativize_path(&mut rel_path, dir);
        let mut row = MediaRow::of(m);
        if let Some(lut) = row.input_lut.to_mut().as_mut() {
            relativize_path(lut, dir);
        }
        let body = mp_enc(&row)?;
        ins.execute(params![
            sql_id(m.id),
            ord as i64,
            rel_path.to_string_lossy().as_ref(),
            m.name,
            m.bin,
            m.size,
            m.mtime_ns,
            body,
        ])
        .map_err(|e| Error::internal(e.to_string()))?;
        Ok(())
    };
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
                "INSERT OR REPLACE INTO media (id, ord, path, name, bin, size, mtime_ns, body) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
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
            write_row(&mut ins, ord, m)?;
        }
        return Ok(());
    }
    tx.execute("DELETE FROM media", [])
        .map_err(|e| Error::internal(e.to_string()))?;
    let mut ins = tx
        .prepare_cached(
            "INSERT INTO media (id, ord, path, name, bin, size, mtime_ns, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (ord, m) in new.iter().enumerate() {
        write_row(&mut ins, ord, m)?;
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
        let body = mp_enc(&row)?;
        tx.execute(
            "INSERT OR REPLACE INTO timelines \
             (id, ord, name, bin, fps_num, fps_den, drop_frame, start_tc, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                sql_id(new_t.id),
                ord as i64,
                new_t.name,
                new_t.bin,
                new_t.sheet.fps.num(),
                new_t.sheet.fps.den(),
                new_t.sheet.drop_frame,
                new_t.sheet.start_tc,
                body,
            ],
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
        let body = mp_enc(&row)?;
        tx.execute(
            "INSERT OR REPLACE INTO compounds \
             (id, ord, name, bin, removed, sequence_id, fps_num, fps_den, drop_frame, start_tc, frames, multicam, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                sql_id(new_k.id),
                ord as i64,
                new_k.name,
                new_k.bin,
                new_k.removed,
                new_k.sequence_id,
                new_k.sheet.fps.num(),
                new_k.sheet.fps.den(),
                new_k.sheet.drop_frame,
                new_k.sheet.start_tc,
                new_k.frames,
                new_k.multicam,
                body,
            ],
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
    let kind: i64 = match tr.kind {
        TrackKind::Video => 0,
        TrackKind::Audio => 1,
    };
    let body = mp_enc(&row)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO tracks \
         (owner, id, ord, kind, name, locked, muted, solo, body) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        sql_id(owner),
        sql_id(tr.id),
        ord as i64,
        kind,
        tr.name,
        tr.locked,
        tr.muted,
        tr.solo,
        body,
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
    let body = encode_clip(tx, &clip, blob_hashes)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO clips \
         (owner, id, track_id, layer, start, duration, source_in, video, enabled, rendered, media_id, body) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        sql_id(owner),
        sql_id(clip.id),
        sql_id(track),
        layer,
        clip.start,
        clip.duration,
        clip.source_in,
        clip.video,
        clip.enabled,
        clip.rendered,
        clip.media().map(sql_id),
        body,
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
    let SubtitleTrack {
        id,
        name,
        language,
        shown,
        destination,
        locked,
        style,
        cues: _,
    } = sr;
    let style_bytes = mp_enc(style)?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO subtitles \
         (tl_id, id, ord, name, language, shown, destination, locked, style) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .map_err(|e| Error::internal(e.to_string()))?
    .execute(params![
        sql_id(tl_id),
        sql_id(*id),
        ord as i64,
        name,
        language,
        *shown,
        *destination,
        *locked,
        style_bytes,
    ])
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
            let body = mp_enc(&CueRow::of(new_c))?;
            tx.prepare_cached(
                "INSERT OR REPLACE INTO cues \
                 (tl_id, sub_id, id, ord, start, duration, text, body) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .map_err(|e| Error::internal(e.to_string()))?
            .execute(params![
                sql_id(tl_id),
                sql_id(sub_id),
                sql_id(new_c.id),
                ord as i64,
                new_c.start,
                new_c.duration,
                new_c.text,
                body,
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
            "INSERT INTO cues (tl_id, sub_id, id, ord, start, duration, text, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .map_err(|e| Error::internal(e.to_string()))?;
    for (ord, new_c) in new.iter().enumerate() {
        let body = mp_enc(&CueRow::of(new_c))?;
        ins.execute(params![
            sql_id(tl_id),
            sql_id(sub_id),
            sql_id(new_c.id),
            ord as i64,
            new_c.start,
            new_c.duration,
            new_c.text,
            body,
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
    let raw = mp_enc(&**arc)?;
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

struct ClipCols {
    id: ClipId,
    duration: i64,
    source_in: i64,
    video: bool,
    enabled: bool,
    rendered: bool,
    media_id: Option<MediaId>,
}

fn encode_clip(
    tx: &Connection,
    clip: &Clip,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<Vec<u8>> {
    if !clip_has_heavy_blobs(clip) {
        let row = ClipRow::of(clip, Cow::Borrowed(&clip.picture), None, Vec::new());
        return mp_enc(&row);
    }
    let mut light_picture = clip.picture.as_ref().map(|s| (**s).clone());
    let mut stab_blob = None;
    let mut sample_blobs = Vec::new();
    if let Some(pic) = light_picture.as_mut() {
        if let Some(made) = pic
            .stabilization
            .as_mut()
            .and_then(|s| s.made.as_mut())
            .filter(|m| m.frames.len() >= BLOB_MIN_SAMPLES)
        {
            stab_blob = Some(store_frames_blob(tx, &made.frames, blob_hashes)?);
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
                        sample_blobs.push((ni, pi, hash));
                        mp.samples = Arc::new(Vec::new());
                    }
                }
            }
        }
    }
    let row = ClipRow::of(
        clip,
        Cow::Owned(light_picture.map(Shared::new)),
        stab_blob,
        sample_blobs,
    );
    mp_enc(&row)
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
    let items: Vec<T> = mp_dec(path, &raw)?;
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
    cols: ClipCols,
    body: &[u8],
    frame_cache: &mut HashMap<String, Arc<Vec<[f32; 8]>>>,
    sample_cache: &mut HashMap<String, Arc<Vec<PathSample>>>,
    blob_hashes: Option<&BlobHashCache>,
) -> Result<Clip> {
    let wrong =
        |msg: &str| Error::invalid(format!("{} is not a vidcut project: {msg}", path.display()));
    let row: ClipRow = mp_dec(path, body)?;
    let source = match cols.media_id {
        Some(mid) => {
            if row.source.is_some() {
                return Err(wrong("clip has both media_id and source"));
            }
            ClipSource::Media(mid)
        }
        None => row
            .source
            .map(Cow::into_owned)
            .ok_or_else(|| wrong("clip missing source"))?,
    };
    let mut picture = row.picture.into_owned();
    if (row.stab_blob.is_some() || !row.sample_blobs.is_empty())
        && let Some(shared) = picture.take()
    {
        let mut pic = shared.into_inner();
        if let Some(hash) = row.stab_blob {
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
        if !row.sample_blobs.is_empty()
            && let Some(comp) = pic.composition.as_mut()
        {
            for (ni, pi, hash) in row.sample_blobs {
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
        picture = Some(Shared::new(pic));
    }
    Ok(Clip {
        id: cols.id,
        source,
        duration: cols.duration,
        source_in: cols.source_in,
        phase: row.phase,
        video: cols.video,
        audio: row.audio.into_owned(),
        enabled: cols.enabled,
        name: row.name.into_owned(),
        effects: row.effects.into_owned(),
        picture,
        speed: row.speed.into_owned(),
        retime: row.retime,
        color: row.color.into_owned(),
        render_cache: row.render_cache,
        link: row.link,
        linked_at: row.linked_at,
        color_group: row.color_group,
        versions: row.versions.into_owned(),
        takes: row.takes.into_owned(),
        camera_raw: row.camera_raw.into_owned(),
        rendered: cols.rendered,
        grade_modified: row.grade_modified,
        sound_channels: row.sound_channels.into_owned(),
        markers: row.markers.into_owned(),
    })
}

pub(crate) fn gc_blobs(tx: &Connection) -> Result<()> {
    let mut used = HashSet::new();
    {
        let mut stmt = tx
            .prepare_cached("SELECT body FROM clips")
            .map_err(|e| Error::internal(e.to_string()))?;
        let mut rows = stmt.query([]).map_err(|e| Error::internal(e.to_string()))?;
        while let Some(r) = rows.next().map_err(|e| Error::internal(e.to_string()))? {
            let raw: Vec<u8> = r.get(0).map_err(|e| Error::internal(e.to_string()))?;
            if let Ok(refs) = rmp_serde::from_slice::<ClipBlobRefs>(&raw) {
                if let Some(hash) = refs.stab_blob {
                    used.insert(hash);
                }
                for (_, _, hash) in refs.sample_blobs {
                    used.insert(hash);
                }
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

fn resolve_path(file: &mut PathBuf, dir: &Path) {
    if !absolute_anywhere(file) {
        *file = dir.join(native(file));
    }
}

pub(crate) fn relativize_project(project: &mut Project, dir: &Path) {
    relativize_settings(&mut project.settings, dir);
    for m in project.media.iter_mut() {
        relativize_media(m, dir);
    }
}

pub(crate) fn relativize_change(change: &mut ProjectChange, dir: &Path) {
    if let Some(settings) = change.settings.as_mut() {
        relativize_settings(&mut settings.before, dir);
        relativize_settings(&mut settings.after, dir);
    }
    if let Some(media) = change.media.as_mut() {
        for (_, m) in &mut media.removed {
            relativize_media(m, dir);
        }
        for (_, m) in &mut media.added {
            relativize_media(m, dir);
        }
        for (_, swap) in &mut media.modified {
            relativize_media(&mut swap.before, dir);
            relativize_media(&mut swap.after, dir);
        }
    }
}

pub(crate) fn resolve_change(change: &mut ProjectChange, dir: &Path) {
    if let Some(settings) = change.settings.as_mut() {
        resolve_settings(&mut settings.before, dir);
        resolve_settings(&mut settings.after, dir);
    }
    if let Some(media) = change.media.as_mut() {
        for (_, m) in &mut media.removed {
            resolve_media(m, dir);
        }
        for (_, m) in &mut media.added {
            resolve_media(m, dir);
        }
        for (_, swap) in &mut media.modified {
            resolve_media(&mut swap.before, dir);
            resolve_media(&mut swap.after, dir);
        }
    }
}

fn relativize_media(m: &mut Media, dir: &Path) {
    relativize_path(&mut m.path, dir);
    if let Some(lut) = m.input_lut.as_mut() {
        relativize_path(lut, dir);
    }
}

fn resolve_media(m: &mut Media, dir: &Path) {
    resolve_path(&mut m.path, dir);
    if let Some(lut) = m.input_lut.as_mut() {
        resolve_path(lut, dir);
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

fn resolve_settings(settings: &mut Settings, dir: &Path) {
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

pub(crate) fn resolve_paths(project: &mut Project, dir: &Path) {
    let Project {
        media, settings, ..
    } = project;
    for m in media.iter_mut() {
        resolve_media(m, dir);
    }
    resolve_settings(settings, dir);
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

    use super::*;
    use crate::test_support::FakeEnv;
    use vidcut_commands::{
        ClipRef, ClipSet, EditCommand, Envelope, HistoryUndo, MediaCommand, OneOrMany,
        ProjectCommand, Request,
    };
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
        let request = Envelope::new(Request::Media(MediaCommand::BinsAdd {
            path: name.to_string(),
        }));
        transact_editor(store, |ed| {
            ed.apply(request, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
        })
        .unwrap();
    }

    fn external_flip_ripple(path: &Path) {
        let conn = open_conn(path).unwrap();
        let body: Vec<u8> = conn
            .query_row("SELECT body FROM meta WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        let mut row: MetaRow = mp_dec(path, &body).unwrap();
        row.settings.to_mut().ripple_on = false;
        let swapped = mp_enc(&row).unwrap();
        conn.execute("UPDATE meta SET body = ?1 WHERE id = 1", params![swapped])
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
        let request = Envelope {
            dry_run: true,
            ..Envelope::new(Request::Media(MediaCommand::BinsAdd {
                path: "b".to_string(),
            }))
        };
        transact_editor(&store, |ed| {
            ed.apply(request, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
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
        let (count, body): (i64, Vec<u8>) = store
            .with_conn(|c| {
                let count = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let body = c
                    .query_row("SELECT body FROM clips WHERE id = 1", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok((count, body))
            })
            .unwrap();
        let refs: ClipBlobRefs = rmp_serde::from_slice(&body).unwrap();
        assert_eq!(count, 1);
        assert_eq!(refs.sample_blobs.len(), 1);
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
        let req = Envelope::new(Request::Edit(EditCommand::ClipSet(ClipSet {
            color: Some("teal".into()),
            ..ClipSet::new(OneOrMany::One(ClipRef::Id(c1)))
        })));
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
                Envelope::new(Request::Edit(EditCommand::EditDelete {
                    clips: OneOrMany::One(ClipRef::Id(c1)),
                    lift: false,
                    alone: false,
                    across: false,
                })),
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
        let rename = Envelope::new(Request::Edit(EditCommand::ClipSet(ClipSet {
            name: Some("renamed".into()),
            ..ClipSet::new(OneOrMany::One(ClipRef::Id(c1)))
        })));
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
        let add_c = Envelope::new(Request::Media(MediaCommand::BinsAdd {
            path: "c".to_string(),
        }));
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
        let undo = Envelope::new(Request::Project(ProjectCommand::HistoryUndo(HistoryUndo {
            steps: 1,
        })));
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
        let relink = Envelope::new(Request::Media(MediaCommand::MediaRelink {
            media: Some(OneOrMany::One(m1)),
            path: Some(a.join("sub").join("clip.mp4")),
            search: Vec::new(),
        }));
        transact_editor(&store, |ed| env.apply_with_env(ed, relink, None)).unwrap();
        store.close();
        drop(store);
        std::fs::rename(&a, &b).unwrap();
        let mut moved = load_editor(&Store::open(&b.join("p.vidcut")).unwrap()).unwrap();
        let undo = Envelope::new(Request::Project(ProjectCommand::HistoryUndo(HistoryUndo {
            steps: 1,
        })));
        moved
            .apply(undo, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
            .unwrap();
        assert_eq!(moved.project().media(m1).unwrap().path, b.join("clip.mp4"));
    }

    #[test]
    fn lut_paths_in_change_relativize_and_resolve_across_folders() {
        use vidcut_commands::history::{ListChange, Swap};
        use vidcut_project::model::MonitorLut;

        let dir = tempfile::tempdir().unwrap();
        let root = vidcut_system::dirs::canonical(dir.path()).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        let fixture = crate::test_support::Fixture::new(&[(1.0, false)]);
        let m_before = fixture
            .editor
            .project()
            .media
            .iter()
            .next()
            .unwrap()
            .clone();
        let mut m_after = m_before.clone();
        m_after.input_lut = Some(a.join("luts").join("clip.cube"));
        let s_before = Settings {
            input_lut: Some(a.join("luts").join("base.cube")),
            ..Settings::default()
        };
        let s_after = Settings {
            input_lut: Some(a.join("luts").join("next.cube")),
            color_viewer_lut: MonitorLut::File(a.join("luts").join("view.cube")),
            ..Settings::default()
        };
        let mut c = ProjectChange {
            settings: Some(Swap {
                before: s_before,
                after: s_after,
            }),
            media: Some(ListChange {
                modified: vec![(
                    m_before.id,
                    Swap {
                        before: m_before,
                        after: m_after,
                    },
                )],
                ..ListChange::default()
            }),
            ..ProjectChange::default()
        };
        relativize_change(&mut c, &a);
        let s = c.settings.as_ref().unwrap();
        let m = &c.media.as_ref().unwrap().modified[0].1;
        assert_eq!(
            (
                s.before.input_lut.as_deref(),
                &s.after.color_viewer_lut,
                m.after.input_lut.as_deref(),
            ),
            (
                Some(Path::new("luts/base.cube")),
                &MonitorLut::File(PathBuf::from("luts/view.cube")),
                Some(Path::new("luts/clip.cube")),
            )
        );
        resolve_change(&mut c, &b);
        let s = c.settings.as_ref().unwrap();
        let m = &c.media.as_ref().unwrap().modified[0].1;
        assert_eq!(
            (
                s.before.input_lut.as_deref(),
                &s.after.color_viewer_lut,
                m.after.input_lut.as_deref(),
            ),
            (
                Some(b.join("luts").join("base.cube").as_path()),
                &MonitorLut::File(b.join("luts").join("view.cube")),
                Some(b.join("luts").join("clip.cube").as_path()),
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
        let (blobs, body): (i64, Vec<u8>) = store
            .with_conn(|c| {
                let blobs = c
                    .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                let body = c
                    .query_row("SELECT body FROM clips WHERE id = 1", [], |r| r.get(0))
                    .map_err(|e| sqlite_err(&path, e))?;
                Ok((blobs, body))
            })
            .unwrap();
        let refs: ClipBlobRefs = rmp_serde::from_slice(&body).unwrap();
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
            (blobs, refs.stab_blob.is_some(), frames.len()),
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
                    "INSERT INTO registers (slot, body) VALUES (2, X'81a46e616d6507')",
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
