use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use vidcut_project::model::{MediaId, SheetId, SheetKey, TimelineId};

use indexmap::IndexSet;
use serde::Serialize;
use vidcut_base::Error;
use vidcut_commands::steps::{Span, Steps};
use vidcut_commands::{GeneratorSettings, SourceParams, TimecodeDisplay, ViewerFrame, ViewerMode};
use vidcut_project::Project;
use vidcut_project::lookup::multicam::camera_order;
use vidcut_project::model::{
    Clip, ClipId, Compound, CueId, Generator, GeneratorKind, KeyHolder, Marks, StillId, Timed,
};
use vidcut_project::pace::FileClock;
use vidcut_project::tape::TapeEntry;
use vidcut_project::time::{
    RangeEnd, RangeSpec, Rational, TimeSpec, format_timecode, parse_counter, parse_frame_number,
};

pub const WAVEFORM_RATE: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceoverPhase {
    Opens,
    Counts { until: Instant },
    Records,
}

impl VoiceoverPhase {
    pub fn count(self, now: Instant) -> Option<u64> {
        let Self::Counts { until } = self else {
            return None;
        };
        let left = until.saturating_duration_since(now).as_secs_f64();
        Some((left.ceil() as u64).max(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerId {
    Source,
    Timeline,
}

impl PlayerId {
    pub const ALL: [PlayerId; 2] = [PlayerId::Source, PlayerId::Timeline];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn other(self) -> Self {
        match self {
            Self::Source => Self::Timeline,
            Self::Timeline => Self::Source,
        }
    }

    pub fn of(mode: ViewerMode) -> Self {
        if mode == ViewerMode::Timeline {
            Self::Timeline
        } else {
            Self::Source
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    pub fraction: f64,
    pub rate: f64,
    pub at: std::time::Instant,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlayerSnap {
    pub loaded: bool,
    pub muted: bool,
    pub frames: i64,
    pub position: i64,
    pub ready: bool,
    pub playing: bool,
    pub speed: f64,
    pub hwdec: String,
    pub error: Option<String>,
    #[serde(skip)]
    pub glide: Option<Glide>,
}

impl PlayerSnap {
    fn settled(&self, now: &Self) -> bool {
        let Self {
            loaded,
            muted,
            frames,
            playing,
            speed,
            hwdec,
            error,
            position: _,
            ready: _,
            glide: _,
        } = self;
        (loaded, muted, frames, playing, speed)
            == (
                &now.loaded,
                &now.muted,
                &now.frames,
                &now.playing,
                &now.speed,
            )
            && (hwdec, error) == (&now.hwdec, &now.error)
    }
}

#[derive(Debug, Clone)]
pub struct ProjectSnap {
    pub path: PathBuf,
    pub project: Arc<Project>,
    pub history: Arc<Steps>,
    pub colors: vidcut_project::model::TimelineSpace,
    pub fonts: Arc<[vidcut_project::model::ProjectFont]>,
}

impl ProjectSnap {
    fn parts(&self) -> impl PartialEq + use<'_> {
        let Self {
            path,
            project,
            history,
            colors,
            fonts,
        } = self;
        let shared = (Arc::as_ptr(project), Arc::as_ptr(history));
        (shared, path, colors, fonts)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewAt {
    Step(usize),
    Version(u64, usize),
}

#[derive(Debug, Clone)]
pub struct HistoryPreview {
    pub at: PreviewAt,
    pub rev: u64,
    pub project: Arc<Project>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flash {
    pub seq: u64,
    pub rev: u64,
    pub clips: Vec<ClipId>,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PoolView {
    pub bin: String,
    pub sort: vidcut_commands::PoolSort,
    pub descending: bool,
    pub view: vidcut_commands::PoolMode,
    pub search: String,
}

pub fn first_letter(name: &str) -> String {
    name.chars()
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().collect())
}

fn named_order(a: Option<&str>, b: Option<&str>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => camera_order(a, b),
    }
}

impl PoolView {
    pub fn media(&self, p: &Project) -> Vec<MediaId> {
        let inside = |b: &str| {
            self.bin.is_empty() || b == self.bin || b.starts_with(&format!("{}/", self.bin))
        };
        let mut media: Vec<&vidcut_project::model::Media> = (p.pool_media())
            .filter(|m| inside(&m.bin) && m.matte.as_ref().is_none_or(|x| x.of.is_none()))
            .collect();
        use vidcut_commands::{PoolMode, PoolSort};
        let start = |m: &vidcut_project::model::Media| {
            m.info.timecode.map_or(0.0, |t| t.label_seconds()) + m.skipped()
        };
        let by_start = |a: &vidcut_project::model::Media, b: &vidcut_project::model::Media| {
            start(a).total_cmp(&start(b))
        };
        match self.sort {
            PoolSort::Camera => media.sort_by(|a, b| {
                named_order(a.camera.as_deref(), b.camera.as_deref()).then(by_start(a, b))
            }),
            PoolSort::DateTime => {
                media.sort_by(|a, b| a.created.cmp(&b.created).then(by_start(a, b)));
            }
            PoolSort::Bin => {
                media.sort_by(|a, b| camera_order(&a.bin, &b.bin).then(by_start(a, b)));
            }
            PoolSort::SceneShot => media.sort_by(|a, b| {
                named_order(a.scene.as_deref(), b.scene.as_deref())
                    .then(named_order(a.shot.as_deref(), b.shot.as_deref()))
                    .then(named_order(a.take.as_deref(), b.take.as_deref()))
            }),
            PoolSort::ClipColor => media.sort_by(|a, b| {
                named_order(a.color.as_deref(), b.color.as_deref()).then(by_start(a, b))
            }),
            PoolSort::OnlineStatus => media.sort_by_key(|m| m.fresh_proxy().is_some()),
            PoolSort::Added => media.sort_by_key(|m| m.imported_ms),
            PoolSort::Name if self.view == PoolMode::Metadata => media.sort_by(|a, b| {
                first_letter(&a.name)
                    .cmp(&first_letter(&b.name))
                    .then(start(a).total_cmp(&start(b)))
            }),
            PoolSort::Name => media.sort_by_key(|m| m.name.to_lowercase()),
            PoolSort::Duration => media.sort_by_key(|m| p.media_frames(m)),
            PoolSort::Date => media.sort_by_key(|m| m.mtime_ns),
            PoolSort::Timecode if self.view == PoolMode::Metadata => {
                media.sort_by(|a, b| a.created.cmp(&b.created).then(by_start(a, b)));
            }
            PoolSort::Timecode => media.sort_by(|a, b| start(a).total_cmp(&start(b))),
        }
        if self.descending {
            media.reverse();
        }
        media.into_iter().map(|m| m.id).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CopiedClip {
    pub name: String,
    pub picked: Vec<vidcut_commands::ClipAttribute>,
    pub copy: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Picks(Arc<PickedItems>);

#[derive(Debug, Default)]
struct PickedItems {
    ids: IndexSet<KeyHolder>,
    clips: Vec<usize>,
    cues: Vec<usize>,
}

impl Picks {
    pub fn of_clips(clips: impl IntoIterator<Item = ClipId>) -> Self {
        Self::default().with(clips, [])
    }

    pub fn with(
        &self,
        clips: impl IntoIterator<Item = ClipId>,
        cues: impl IntoIterator<Item = CueId>,
    ) -> Self {
        let clips = clips.into_iter().map(KeyHolder::Clip);
        let given: IndexSet<KeyHolder> =
            (clips.chain(cues.into_iter().map(KeyHolder::Cue))).collect();
        let stay = self.iter().filter(|&id| given.contains(id));
        let ids: IndexSet<KeyHolder> = stay.chain(&given).copied().collect();
        let (mut clips, mut cues) = (Vec::new(), Vec::new());
        for id in &given {
            let places = match id {
                KeyHolder::Clip(_) => &mut clips,
                KeyHolder::Cue(_) => &mut cues,
            };
            places.extend(ids.get_index_of(id));
        }
        Self(Arc::new(PickedItems { ids, clips, cues }))
    }

    pub fn retain(&mut self, keep: impl Fn(KeyHolder) -> bool) {
        if !self.iter().all(|&id| keep(id)) {
            *self = self.with(
                self.clips().iter().filter(|&id| keep(KeyHolder::Clip(id))),
                self.cues().iter().filter(|&id| keep(KeyHolder::Cue(id))),
            );
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn iter(&self) -> impl Iterator<Item = &KeyHolder> {
        self.0.ids.iter()
    }

    pub fn first(&self) -> Option<KeyHolder> {
        self.0.ids.first().copied()
    }

    pub fn contains(&self, id: &KeyHolder) -> bool {
        self.0.ids.contains(id)
    }

    pub fn is_empty(&self) -> bool {
        self.0.ids.is_empty()
    }

    pub fn clips(&self) -> Picked<'_, ClipId> {
        Picked::new(&self.0.ids, &self.0.clips)
    }

    pub fn cues(&self) -> Picked<'_, CueId> {
        Picked::new(&self.0.ids, &self.0.cues)
    }
}

impl PartialEq for Picks {
    fn eq(&self, other: &Self) -> bool {
        self.same(other)
            || self.iter().eq(other.iter())
                && self.0.clips == other.0.clips
                && self.0.cues == other.0.cues
    }
}

impl Eq for Picks {}

impl Hash for Picks {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for id in self.iter() {
            id.hash(state);
        }
    }
}

pub trait PickedId: Copy {
    fn of(id: KeyHolder) -> Option<Self>;
    fn holder(self) -> KeyHolder;
}

impl PickedId for ClipId {
    fn of(id: KeyHolder) -> Option<Self> {
        match id {
            KeyHolder::Clip(id) => Some(id),
            KeyHolder::Cue(_) => None,
        }
    }

    fn holder(self) -> KeyHolder {
        KeyHolder::Clip(self)
    }
}

impl PickedId for CueId {
    fn of(id: KeyHolder) -> Option<Self> {
        match id {
            KeyHolder::Cue(id) => Some(id),
            KeyHolder::Clip(_) => None,
        }
    }

    fn holder(self) -> KeyHolder {
        KeyHolder::Cue(self)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Picked<'a, T> {
    ids: &'a IndexSet<KeyHolder>,
    places: &'a [usize],
    kind: PhantomData<T>,
}

impl<T: PickedId> PartialEq for Picked<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.ids, other.ids)
            || self.iter().map(T::holder).eq(other.iter().map(T::holder))
    }
}

impl<'a, T: PickedId> Picked<'a, T> {
    fn new(ids: &'a IndexSet<KeyHolder>, places: &'a [usize]) -> Self {
        let kind = PhantomData;
        Self { ids, places, kind }
    }

    pub fn iter(self) -> impl Iterator<Item = T> + Clone + 'a {
        let ids = self.ids;
        self.places.iter().filter_map(move |&at| T::of(ids[at]))
    }

    pub fn same(self, other: Self) -> bool {
        std::ptr::eq(self.ids, other.ids) || self.is_empty() && other.is_empty()
    }

    pub fn first(self) -> Option<T> {
        self.iter().next()
    }

    pub fn only(self) -> Option<T> {
        self.first().filter(|_| self.len() == 1)
    }

    pub fn contains(self, id: T) -> bool {
        self.ids.contains(&id.holder())
    }

    pub fn len(self) -> usize {
        self.places.len()
    }

    pub fn is_empty(self) -> bool {
        self.places.is_empty()
    }

    pub fn to_vec(self) -> Vec<T> {
        self.iter().collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub items: Picks,
    pub media: Vec<MediaId>,
    pub thumbnails: Vec<ClipId>,
    pub stills: Vec<StillId>,
    pub ranges: Vec<vidcut_commands::FrameRange>,
}

impl Selection {
    pub fn clips(&self) -> Picked<'_, ClipId> {
        self.items.clips()
    }

    pub fn cues(&self) -> Picked<'_, CueId> {
        self.items.cues()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub seq: u64,
    pub text: String,
    pub error: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimelineSource {
    pub clip: ClipId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineId>,
    pub name: String,
    pub marks: Marks,
    pub position: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceGenerator {
    pub kind: GeneratorKind,
    pub settings: GeneratorSettings,
    pub generator: Generator,
    pub frames: i64,
    pub marks: Marks,
}

impl SourceGenerator {
    pub fn name(&self) -> &str {
        vidcut_project::generators::name(&self.generator)
    }

    pub fn range(&self) -> (i64, i64) {
        (
            self.marks.mark_in.unwrap_or(0),
            self.marks.mark_out.unwrap_or(self.frames),
        )
    }

    pub fn source(&self) -> SourceParams {
        SourceParams {
            generator: Some(self.kind),
            settings: self.settings.clone(),
            range: (!self.marks.is_empty()).then(|| {
                let (a, b) = self.range();
                RangeSpec {
                    start: TimeSpec::Frames(a),
                    end: RangeEnd::At(TimeSpec::Frames(b)),
                }
            }),
            ..SourceParams::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RegistersSnapshot {
    pub project: Vec<vidcut_commands::RegisterSummary>,
    pub global: Vec<vidcut_commands::RegisterSummary>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub seq: u64,
    pub pid: u32,
    pub socket: Option<PathBuf>,
    pub project: Option<ProjectSnap>,
    pub viewer: ViewerMode,
    pub viewer_frame: ViewerFrame,
    pub last_source: ViewerMode,
    pub source: PlayerSnap,
    pub timeline: PlayerSnap,
    pub source_media: Option<MediaId>,
    pub source_generator: Option<SourceGenerator>,
    pub source_compound: Option<TimelineId>,
    pub source_loaded_timeline: Option<TimelineId>,
    pub timeline_open_seq: u64,
    pub source_timeline: Option<TimelineSource>,
    pub playheads: Arc<HashMap<SheetKey, i64>>,
    pub source_grid: Arc<vidcut_project::lookup::multicam::SourceGrid>,
    pub multi_marks: Marks,
    pub multi_alone: bool,
    pub multicam: bool,
    pub angle_tracks: vidcut_project::model::AngleTracks,
    pub multicam_grid: vidcut_project::model::MulticamGrid,
    pub multicam_page: u32,
    pub tape: Arc<Vec<TapeEntry>>,
    pub selection: Selection,
    pub pool: PoolView,
    pub clipboard: usize,
    pub copied_clip: Option<Arc<CopiedClip>>,
    pub key_clipboard: usize,
    pub automation_clipboard: Option<(
        vidcut_project::model::TrackOrVca,
        vidcut_project::automation::Param,
        Vec<vidcut_project::automation::Param>,
    )>,
    pub node_clipboard: bool,
    pub grade_clipboard: bool,
    pub window_clipboard: Option<vidcut_project::model::WindowKind>,
    pub notices: Arc<VecDeque<Notice>>,
    pub thumbs: Arc<HashSet<MediaId>>,
    pub missing: Arc<HashSet<MediaId>>,
    pub transcribed: Arc<HashSet<MediaId>>,
    pub fillers: Arc<std::collections::BTreeMap<String, Vec<String>>>,
    pub lost_proxies: Arc<HashMap<MediaId, PathBuf>>,
    pub render_cache: Arc<Vec<vidcut_project::render_cache::Part>>,
    pub proxy_dir: Arc<Path>,
    pub still_dir: Arc<Path>,
    pub powergrades: Arc<vidcut_project::model::PowerGrades>,
    pub powergrades_dir: Arc<Path>,
    pub waveforms: Arc<HashMap<MediaId, Arc<vidcut_project::waveform::Waveform>>>,
    pub jobs: Arc<Vec<crate::JobInfo>>,
    pub audio_scrubbing: bool,
    pub playback_post_roll: bool,
    pub shuttle_audio: vidcut_settings::preferences::ShuttleAudio,
    pub shuttle_ramp: bool,
    pub shuttle_step: f64,
    pub loudness: vidcut_project::playback::LoudnessMeters,
    pub loudness_changes: u64,
    pub loudness_absolute: bool,
    pub loudness_history: vidcut_project::loudness::HistoryView,
    pub looping: bool,
    pub voiceover: Option<VoiceoverPhase>,
    pub fast_review: bool,
    pub video_only: bool,
    pub audio_only: bool,
    pub edit_only_rev: u64,
    pub source_controls: vidcut_commands::SourceControls,
    pub source_controls_rev: u64,
    pub stats: bool,
    pub timecode_display: TimecodeDisplay,
    pub timer1_origin: Timer1Origin,
    pub guides: vidcut_settings::preferences::Guides,
    pub scopes: vidcut_settings::preferences::Scopes,
    pub favorite_effects: Arc<Vec<String>>,
    pub lut_folders: Arc<Vec<PathBuf>>,
    pub luts: Arc<vidcut_project::luts::LutList>,
    pub luts_read: u64,
    pub show_upscale: bool,
    pub decompose_on_edit: bool,
    pub create_tracks_on_edit: bool,
    pub automation_glide_ms: u32,
    pub fast_nudge_frames: u32,
    pub pre_roll_secs: f64,
    pub post_roll_secs: f64,
    pub show_playhead_shadow: bool,
    pub pre_playhead_shadow_frames: u32,
    pub post_playhead_shadow_frames: u32,
    pub trim_editor_single_viewer: bool,
    pub prioritize_in_out_paste: bool,
    pub switching_clips: vidcut_settings::preferences::SwitchingClips,
    pub show_thumbnails: bool,
    pub disable_thumbnail_refresh: bool,
    pub bindings: Arc<vidcut_settings::shortcuts::Bindings>,
    pub index_layout: Option<String>,
    pub index_layouts:
        Arc<std::collections::BTreeMap<String, vidcut_settings::preferences::IndexColumnLayout>>,
    pub preview_error: Option<String>,
    pub theme: Arc<vidcut_settings::themes::Theme>,
    pub layout_locked: bool,
    pub active_layout: String,
    pub layout_prefs_rev: u64,
    pub history_preview: Option<Arc<HistoryPreview>>,
    pub flash: Option<Arc<Flash>>,
    pub registers: Arc<RegistersSnapshot>,
}

macro_rules! unchanged {
    ($a:ident, $b:ident, equal: [$($equal:ident),* $(,)?], shared: [$($shared:ident),* $(,)?]) => {{
        let Snapshot {
            $($equal,)*
            $($shared,)*
            project,
            history_preview,
            source,
            timeline,
            seq: _,
            loudness: _,
        } = $a;
        project.as_ref().map(ProjectSnap::parts) == $b.project.as_ref().map(ProjectSnap::parts)
            && history_preview.as_ref().map(Arc::as_ptr) == $b.history_preview.as_ref().map(Arc::as_ptr)
            && source.settled(&$b.source)
            && timeline.settled(&$b.timeline)
            $(&& *$equal == $b.$equal)*
            $(&& Arc::ptr_eq($shared, &$b.$shared))*
    }};
}

impl Snapshot {
    pub fn settled(&self, now: &Self) -> bool {
        unchanged!(
            self, now,
            equal: [
                pid, socket, viewer, viewer_frame, last_source, source_media, source_generator,
                source_compound, source_loaded_timeline, timeline_open_seq, source_timeline,
                playheads, multi_marks, multi_alone, multicam, angle_tracks, multicam_grid,
                multicam_page, selection, pool, clipboard, copied_clip, key_clipboard,
                automation_clipboard, node_clipboard, grade_clipboard, window_clipboard,
                proxy_dir, still_dir, powergrades_dir, audio_scrubbing, playback_post_roll,
                shuttle_audio, shuttle_ramp, shuttle_step, loudness_absolute, loudness_history,
                loudness_changes, looping, voiceover,
                fast_review, video_only, audio_only, edit_only_rev, source_controls,
                source_controls_rev, stats, timecode_display, timer1_origin, guides, scopes,
                luts_read, show_upscale, decompose_on_edit, create_tracks_on_edit,
                automation_glide_ms, fast_nudge_frames, pre_roll_secs, post_roll_secs,
                show_playhead_shadow, pre_playhead_shadow_frames, post_playhead_shadow_frames,
                trim_editor_single_viewer, prioritize_in_out_paste, switching_clips,
                show_thumbnails, disable_thumbnail_refresh, index_layout, preview_error,
                layout_locked, active_layout, layout_prefs_rev, flash,
            ],
            shared: [
                source_grid, tape, notices, thumbs, missing, transcribed, fillers,
                lost_proxies, render_cache, powergrades, waveforms, jobs, favorite_effects,
                lut_folders, luts, bindings, index_layouts, theme, registers,
            ]
        )
    }

    pub fn player(&self, id: PlayerId) -> &PlayerSnap {
        match id {
            PlayerId::Source => &self.source,
            PlayerId::Timeline => &self.timeline,
        }
    }

    pub fn active(&self) -> &PlayerSnap {
        self.player(PlayerId::of(self.viewer))
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref().map(|p| &*p.project)
    }

    pub fn open_generator(&self) -> Option<&SourceGenerator> {
        self.source_generator
            .as_ref()
            .filter(|_| self.viewer == ViewerMode::SourceClip)
    }

    pub fn open_compound(&self) -> Option<&Compound> {
        let id = self.source_compound?;
        let shown = self.viewer == ViewerMode::SourceClip && self.source_media.is_none();
        self.project()?.pooled_compound(id).filter(|_| shown)
    }

    pub fn loaded_source_timeline(&self) -> Option<&vidcut_project::model::Timeline> {
        let id = self.source_loaded_timeline?;
        let shown = self.last_source == ViewerMode::SourceClip
            && self.source_media.is_none()
            && self.source_compound.is_none()
            && self.source_generator.is_none();
        self.project()?.find_timeline(id).filter(|_| shown)
    }

    pub fn open_source_timeline(&self) -> Option<&vidcut_project::model::Timeline> {
        self.loaded_source_timeline().filter(|_| {
            self.viewer == ViewerMode::SourceClip && self.open_timeline_clip().is_none()
        })
    }

    pub fn open_timeline_clip(&self) -> Option<&TimelineSource> {
        self.source_timeline.as_ref().filter(|t| {
            self.viewer == ViewerMode::SourceClip
                && match t.timeline {
                    Some(id) => {
                        self.source_media.is_none()
                            && self.source_compound.is_none()
                            && self.source_generator.is_none()
                            && self.source_loaded_timeline == Some(id)
                    }
                    None => self.source_media.is_some_and(|m| t.media == Some(m)),
                }
        })
    }

    pub fn viewer_marks(&self) -> Option<&Marks> {
        match self.viewer {
            ViewerMode::MultiSource if !self.multi_alone => Some(&self.multi_marks),
            _ => match (
                self.open_generator(),
                self.open_compound(),
                self.open_source_timeline(),
            ) {
                (Some(g), _, _) => Some(&g.marks),
                (None, Some(k), _) => Some(k.contents().marks),
                (None, None, Some(t)) => self.project().and_then(|p| {
                    p.timeline_contents()
                        .find(|(tl, _)| tl.id == t.id)
                        .map(|(_, s)| s.marks)
                }),
                (None, None, None) => self.open_timeline_clip().map(|t| &t.marks),
            },
        }
    }

    pub fn source_at(&self) -> Option<(MediaId, i64)> {
        match self.viewer {
            ViewerMode::SourceClip => self.source_media.map(|m| (m, self.source.position)),
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let e = source_entry(self.viewer, &self.tape, self.source.position)?;
                let k = self.source.position - e.start;
                let frame = match self.project().and_then(|p| Some((p, p.media(e.media)?))) {
                    Some((p, m)) => p.clip_frame_at(m, k as f64),
                    None => k,
                };
                Some((e.media, frame))
            }
            ViewerMode::Timeline => None,
        }
    }

    pub fn source_position(&self, frame: i64) -> i64 {
        match self.viewer {
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let Some(e) = source_entry(self.viewer, &self.tape, self.source.position) else {
                    return frame;
                };
                let k = match self.project().and_then(|p| Some((p, p.media(e.media)?))) {
                    Some((p, m)) => p.tape_frame(m, frame),
                    None => frame,
                };
                e.start + k
            }
            ViewerMode::SourceClip | ViewerMode::Timeline => frame,
        }
    }

    pub fn viewer_fps(&self) -> Rational {
        let p = self.project();
        let fps = p.map_or(Rational::new(30, 1).expect("valid"), |p| p.fps());
        let tl = self.open_source_timeline().or_else(|| {
            let id = self.open_timeline_clip()?.timeline?;
            p?.find_timeline(id)
        });
        if let Some(t) = tl {
            return t.sheet.fps;
        }
        match (self.viewer, p, self.source_media) {
            (ViewerMode::SourceClip, Some(p), Some(m)) => p.media(m).map_or(fps, |m| m.rate(fps)),
            _ => fps,
        }
    }

    pub fn timecode_view(&self, sheet_id: &SheetId) -> TimecodeView<'_> {
        let playhead = self.active().position;
        let mut view = timecode_view(
            sheet_id,
            self.project(),
            self.viewer,
            playhead,
            &self.tape,
            self.timecode_display,
            self.timer1_origin.zero(PlayerId::of(self.viewer)),
            self.source_media,
        );
        let tl = self.open_source_timeline().or_else(|| {
            let id = self.open_timeline_clip()?.timeline?;
            self.project()?.find_timeline(id)
        });
        if let (Some(p), Some(t)) = (self.project(), tl) {
            apply_source_timeline_timecode(&mut view, p, t);
        }
        view
    }

    pub fn timecode_text(&self, sheet_id: &SheetId) -> String {
        format_timecode_field(&self.timecode_view(sheet_id)).unwrap_or_else(|| "-".into())
    }
}

pub fn tape_at(tape: &[TapeEntry], position: i64) -> Option<&TapeEntry> {
    tape.iter()
        .find(|e| position < e.start + e.frames)
        .or(tape.last())
}

pub fn source_entry(viewer: ViewerMode, tape: &[TapeEntry], position: i64) -> Option<&TapeEntry> {
    match viewer {
        ViewerMode::SourceTape => tape_at(tape, position),
        ViewerMode::MultiSource => tape
            .iter()
            .find(|e| e.start <= position && position < e.start + e.frames),
        ViewerMode::SourceClip | ViewerMode::Timeline => None,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Timer1Origin {
    pub source: Option<i64>,
    pub timeline: Option<i64>,
}

impl Timer1Origin {
    pub fn zero(self, player: PlayerId) -> i64 {
        match player {
            PlayerId::Source => self.source.unwrap_or(0),
            PlayerId::Timeline => self.timeline.unwrap_or(0),
        }
    }

    pub fn reset(&mut self, player: PlayerId, frame: i64) {
        match player {
            PlayerId::Source => self.source = Some(frame),
            PlayerId::Timeline => self.timeline = Some(frame),
        }
    }
}

fn source_frame_at(
    (project, clip): (Option<&Project>, Option<Timed<&Clip>>),
    viewer: ViewerMode,
    playhead: i64,
    tape: &[TapeEntry],
) -> Option<i64> {
    match viewer {
        ViewerMode::SourceClip => Some(playhead),
        ViewerMode::SourceTape | ViewerMode::MultiSource => {
            let e = source_entry(viewer, tape, playhead)?;
            let k = playhead - e.start;
            Some(match project.and_then(|p| Some((p, p.media(e.media)?))) {
                Some((p, m)) => p.clip_frame_at(m, k as f64),
                None => k,
            })
        }
        ViewerMode::Timeline => {
            let c = clip?;
            Some(FileClock::of(project?, &c).frame(c.content_at(playhead)))
        }
    }
}

pub struct TimecodeView<'a> {
    pub display: TimecodeDisplay,
    pub viewer: ViewerMode,
    pub playhead: i64,
    pub fps: Rational,
    pub drop: bool,
    pub start_tc: i64,
    pub source_fps: Rational,
    pub source_drop: bool,
    pub(crate) source_tc: i64,
    pub(crate) timer_zero: i64,
    pub source_frame: Option<i64>,
    pub(crate) tape_start: i64,
    pub(crate) tape_frames: Option<i64>,
    pub(crate) tape_per: Rational,
    pub clip: Option<Timed<&'a Clip>>,
    pub clock: Option<FileClock>,
}

#[allow(clippy::too_many_arguments)]
pub fn timecode_view<'a>(
    sheet_id: &SheetId,
    project: Option<&'a Project>,
    viewer: ViewerMode,
    playhead: i64,
    tape: &'a [TapeEntry],
    display: TimecodeDisplay,
    timer_zero: i64,
    source_media: Option<MediaId>,
) -> TimecodeView<'a> {
    let entry = source_entry(viewer, tape, playhead);
    let (fps, drop, start_tc) = match project {
        Some(p) => (p.fps(), p.counts_drop_frame(), p.start_tc()),
        None => (Rational::new(30, 1).expect("valid"), false, 0),
    };
    let clip = match viewer {
        ViewerMode::Timeline => project.and_then(|p| p.shown_clip(sheet_id, playhead)),
        ViewerMode::SourceClip | ViewerMode::SourceTape | ViewerMode::MultiSource => None,
    };
    let media = match viewer {
        ViewerMode::SourceClip => source_media,
        ViewerMode::SourceTape | ViewerMode::MultiSource => entry.map(|e| e.media),
        ViewerMode::Timeline => clip.and_then(|c| c.media()),
    };
    let shown = project.zip(media).and_then(|(p, m)| Some((p, p.media(m)?)));
    let (source_fps, source_drop) = shown.map_or((fps, drop), |(p, m)| p.clip_rate(m));
    let source_tc = shown.map_or(0, |(_, m)| m.timecode_at(source_fps).round() as i64);
    let tape_per = shown.map_or(Rational::ONE, |(p, _)| p.fps().over(source_fps));
    let (fps, drop) = match viewer {
        ViewerMode::SourceClip => (source_fps, source_drop),
        ViewerMode::SourceTape | ViewerMode::MultiSource | ViewerMode::Timeline => (fps, drop),
    };
    TimecodeView {
        display,
        viewer,
        playhead,
        fps,
        drop,
        start_tc,
        source_fps,
        source_drop,
        source_tc,
        timer_zero,
        source_frame: source_frame_at((project, clip), viewer, playhead, tape),
        tape_start: entry.map_or(0, |e| e.start),
        tape_frames: entry.map(|e| e.frames),
        tape_per,
        clip,
        clock: project.zip(clip).map(|(p, c)| FileClock::of(p, &c)),
    }
}

pub fn apply_source_timeline_timecode(
    view: &mut TimecodeView<'_>,
    p: &Project,
    t: &vidcut_project::model::Timeline,
) {
    let own = t.format(&p.settings);
    view.fps = own.fps;
    view.drop = own.counts_drop_frame();
    view.start_tc = t.sheet.start_tc;
    view.source_fps = own.fps;
    view.source_drop = own.counts_drop_frame();
    view.source_tc = t.sheet.start_tc;
}

pub fn format_timecode_field(view: &TimecodeView<'_>) -> Option<String> {
    let source = counts_source(view.display, view.viewer);
    if source && view.source_frame.is_none() {
        return None;
    }
    let n = view.source_frame.unwrap_or(0);
    Some(match view.display {
        TimecodeDisplay::Auto if view.viewer.is_source() => {
            format_timecode(n, view.source_fps, view.source_tc, view.source_drop)
        }
        TimecodeDisplay::Auto | TimecodeDisplay::RecordTimecode => {
            format_timecode(view.playhead, view.fps, view.start_tc, view.drop)
        }
        TimecodeDisplay::SourceTimecode => {
            format_timecode(n, view.source_fps, view.source_tc, view.source_drop)
        }
        TimecodeDisplay::SourceFrame => n.to_string(),
        TimecodeDisplay::RecordFrame => view.playhead.to_string(),
        TimecodeDisplay::Timer2 => format_timecode(view.playhead, view.fps, 0, view.drop),
        TimecodeDisplay::Timer1 => {
            format_timecode(view.playhead - view.timer_zero, view.fps, 0, view.drop)
        }
    })
}

pub fn seek_frame(text: &str, view: &TimecodeView<'_>) -> Result<i64, Error> {
    let count = read_count(text, view)?;
    if counts_source(view.display, view.viewer) {
        return source_playhead(count, view);
    }
    match view.display {
        TimecodeDisplay::Timer1 => Ok(view.timer_zero + count),
        TimecodeDisplay::Auto
        | TimecodeDisplay::SourceTimecode
        | TimecodeDisplay::SourceFrame
        | TimecodeDisplay::RecordTimecode
        | TimecodeDisplay::RecordFrame
        | TimecodeDisplay::Timer2 => Ok(count),
    }
}

fn counts_source(display: TimecodeDisplay, viewer: ViewerMode) -> bool {
    match display {
        TimecodeDisplay::Auto => viewer.is_source(),
        TimecodeDisplay::SourceTimecode | TimecodeDisplay::SourceFrame => true,
        TimecodeDisplay::RecordTimecode
        | TimecodeDisplay::RecordFrame
        | TimecodeDisplay::Timer1
        | TimecodeDisplay::Timer2 => false,
    }
}

fn read_count(text: &str, view: &TimecodeView<'_>) -> Result<i64, Error> {
    let unread = || Error::usage("cannot read that count");
    if matches!(
        view.display,
        TimecodeDisplay::SourceFrame | TimecodeDisplay::RecordFrame
    ) {
        return parse_frame_number(text).ok_or_else(unread);
    }
    let (start, fps, drop) = match view.display {
        TimecodeDisplay::RecordTimecode => (view.start_tc, view.fps, view.drop),
        TimecodeDisplay::Auto if !view.viewer.is_source() => (view.start_tc, view.fps, view.drop),
        TimecodeDisplay::Auto | TimecodeDisplay::SourceTimecode => {
            (view.source_tc, view.source_fps, view.source_drop)
        }
        TimecodeDisplay::SourceFrame
        | TimecodeDisplay::RecordFrame
        | TimecodeDisplay::Timer1
        | TimecodeDisplay::Timer2 => (0, view.fps, view.drop),
    };
    parse_counter(text, fps, drop, start).ok_or_else(unread)
}

fn source_playhead(n: i64, view: &TimecodeView<'_>) -> Result<i64, Error> {
    match view.viewer {
        ViewerMode::SourceClip => Ok(n),
        ViewerMode::SourceTape | ViewerMode::MultiSource => {
            let frames = view
                .tape_frames
                .ok_or_else(|| Error::usage("no source frame here"))?;
            let per = view.tape_per;
            let at = n * per.num();
            let k = at.div_euclid(per.den()) + i64::from(at.rem_euclid(per.den()) != 0);
            if !(0..frames).contains(&k) {
                return Err(Error::usage("that frame is outside the clip"));
            }
            Ok(view.tape_start + k)
        }
        ViewerMode::Timeline => {
            let clip = view
                .clip
                .ok_or_else(|| Error::usage("no source frame here"))?;
            let clock = view
                .clock
                .clone()
                .unwrap_or_else(|| FileClock::plain(&clip));
            let shown = |t: i64| clock.frame(clip.content_at(t));
            let frames = (clip.start..clip.end()).map(shown);
            let (lo, hi) = (frames.clone().min(), frames.max());
            if lo.is_none_or(|lo| n < lo) || hi.is_none_or(|hi| n > hi) {
                return Err(Error::usage("that frame is outside the clip"));
            }
            (clip.start..clip.end())
                .min_by_key(|&t| ((shown(t) - n).abs(), t))
                .ok_or_else(|| Error::usage("that frame is outside the clip"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(num: i64, den: i64) -> Rational {
        Rational::new(num, den).unwrap()
    }

    fn view(display: TimecodeDisplay, viewer: ViewerMode) -> TimecodeView<'static> {
        TimecodeView {
            display,
            viewer,
            playhead: 0,
            fps: rate(24, 1),
            drop: false,
            start_tc: 0,
            source_tc: 0,
            source_fps: rate(24, 1),
            source_drop: false,
            timer_zero: 0,
            source_frame: None,
            tape_start: 0,
            tape_frames: None,
            tape_per: Rational::ONE,
            clip: None,
            clock: None,
        }
    }

    fn placed(start: i64, source_in: i64) -> Timed {
        let mut ids = vidcut_project::model::NextIds::first();
        let clip = Clip {
            id: ids.alloc_clip(),
            source: vidcut_project::model::ClipSource::Media(ids.alloc_media()),
            duration: 20,
            source_in,
            phase: 0.0,
            video: true,
            audio: None,
            enabled: true,
            name: None,
            effects: None,
            picture: None,
            speed: None,
            retime: vidcut_project::model::ClipRetime::Project,
            color: None,
            render_cache: vidcut_project::model::ClipCache::Auto,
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
        };
        Timed { start, clip }
    }

    #[test]
    fn record_timecode_adds_the_timeline_start() {
        let mut view = view(TimecodeDisplay::RecordTimecode, ViewerMode::Timeline);
        view.start_tc = 86400;
        assert_eq!(format_timecode_field(&view).as_deref(), Some("01:00:00:00"));
    }

    #[test]
    fn auto_on_a_source_ignores_the_timeline_start() {
        let n = source_frame_at((None, None), ViewerMode::SourceClip, 24, &[]).unwrap();
        let mut view = view(TimecodeDisplay::Auto, ViewerMode::SourceClip);
        view.playhead = 24;
        view.start_tc = 86400;
        view.source_frame = Some(n);
        assert_eq!(format_timecode_field(&view).as_deref(), Some("00:00:01:00"));
    }

    #[test]
    fn drop_frame_record_timecode_uses_a_semicolon() {
        let mut view = view(TimecodeDisplay::RecordTimecode, ViewerMode::Timeline);
        view.fps = rate(30000, 1001);
        view.drop = true;
        assert_eq!(format_timecode_field(&view).as_deref(), Some("00:00:00;00"));
    }

    #[test]
    fn timer1_counts_from_its_zero() {
        let mut view = view(TimecodeDisplay::Timer1, ViewerMode::Timeline);
        view.playhead = 48;
        view.timer_zero = 24;
        assert_eq!(format_timecode_field(&view).as_deref(), Some("00:00:01:00"));
    }

    #[test]
    fn a_source_frame_is_a_whole_number() {
        let mut view = view(TimecodeDisplay::SourceFrame, ViewerMode::SourceClip);
        view.source_frame = Some(100);
        assert_eq!(format_timecode_field(&view).as_deref(), Some("100"));
    }

    #[test]
    fn a_tape_source_frame_is_inside_the_clip() {
        let mut ids = vidcut_project::model::NextIds::first();
        let tape = [TapeEntry {
            media: ids.alloc_media(),
            start: 900,
            frames: 500,
        }];
        let n = source_frame_at((None, None), ViewerMode::SourceTape, 1000, &tape).unwrap();
        let mut view = view(TimecodeDisplay::SourceFrame, ViewerMode::SourceTape);
        view.playhead = 1000;
        view.source_frame = Some(n);
        assert_eq!(format_timecode_field(&view).as_deref(), Some("100"));
    }

    #[test]
    fn a_tape_record_frame_is_the_playhead() {
        let mut view = view(TimecodeDisplay::RecordFrame, ViewerMode::SourceTape);
        view.playhead = 1000;
        assert_eq!(format_timecode_field(&view).as_deref(), Some("1000"));
    }

    #[test]
    fn a_source_count_without_a_frame_is_blank() {
        let view = view(TimecodeDisplay::SourceTimecode, ViewerMode::Timeline);
        assert_eq!(format_timecode_field(&view), None);
    }

    #[test]
    fn a_timeline_source_frame_seeks_that_clip() {
        let clip = placed(10, 5);
        let mut view = view(TimecodeDisplay::SourceFrame, ViewerMode::Timeline);
        view.clip = Some(clip.view());
        assert_eq!(seek_frame("8", &view).unwrap(), 13);
    }
}
