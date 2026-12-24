mod clipboard;

pub(in crate::live) use clipboard::PasteClipsOrCues;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vidcut_base::lru::Lru;
use vidcut_bridge::{CopiedClip, PoolView, Selection, SourceGenerator, TimelineSource};
use vidcut_commands::{FrameRange, SourceControls, ViewerFrame, ViewerMode};
use vidcut_plan::render::TapeEntry;
use vidcut_project::Project;
use vidcut_project::automation::{CopiedLine, Param};
use vidcut_project::lookup::multicam::SourceGrid;
use vidcut_project::model::{
    AngleTracks, ChangedId, ClipId, Copied, CopiedKey, CopiedNode, CueId, Grade, GradeWindow,
    KeyHolder, Marks, MediaId, MulticamGrid, NamedCompound, SheetId, SheetKey, StillId, TimelineId,
    TrackClip, TrackCue, TrackOrVca, WindowKind,
};
use vidcut_project::time::{Rational, rescale};

use crate::live::{POSITIONS_KEPT, Shown, SourceContent};

const PLAYHEADS_KEPT: usize = 64;

struct SourceCache {
    project: Arc<Project>,
    pool: PoolView,
    multi_tape: bool,
}

type AutomationSnap = Option<(TrackOrVca, Param, Vec<Param>)>;

pub(in crate::live) struct WorkspaceSnapshot {
    pub(in crate::live) viewer: ViewerMode,
    pub(in crate::live) viewer_frame: ViewerFrame,
    pub(in crate::live) last_source: ViewerMode,
    pub(in crate::live) source_media: Option<MediaId>,
    pub(in crate::live) source_generator: Option<SourceGenerator>,
    pub(in crate::live) source_compound: Option<TimelineId>,
    pub(in crate::live) source_loaded_timeline: Option<TimelineId>,
    pub(in crate::live) timeline_open_seq: u64,
    pub(in crate::live) source_timeline: Option<TimelineSource>,
    pub(in crate::live) playheads: Arc<HashMap<SheetKey, i64>>,
    pub(in crate::live) source_grid: Arc<SourceGrid>,
    pub(in crate::live) multi_marks: Marks,
    pub(in crate::live) multi_alone: bool,
    pub(in crate::live) multicam: bool,
    pub(in crate::live) angle_tracks: AngleTracks,
    pub(in crate::live) multicam_grid: MulticamGrid,
    pub(in crate::live) tape: Arc<Vec<TapeEntry>>,
    pub(in crate::live) selection: Selection,
    pub(in crate::live) pool: PoolView,
    pub(in crate::live) clipboard: usize,
    pub(in crate::live) copied_clip: Option<Arc<CopiedClip>>,
    pub(in crate::live) key_clipboard: usize,
    pub(in crate::live) automation_clipboard: AutomationSnap,
    pub(in crate::live) node_clipboard: bool,
    pub(in crate::live) grade_clipboard: bool,
    pub(in crate::live) window_clipboard: Option<WindowKind>,
    pub(in crate::live) video_only: bool,
    pub(in crate::live) audio_only: bool,
    pub(in crate::live) edit_only_rev: u64,
    pub(in crate::live) source_controls: SourceControls,
    pub(in crate::live) source_controls_rev: u64,
}

pub(in crate::live) struct WorkspaceOwner {
    selection: Selection,
    pool: PoolView,
    playheads: Lru<SheetKey, i64, PLAYHEADS_KEPT>,
    open_timeline: Option<(PathBuf, SheetKey)>,
    timeline_open_seq: u64,
    viewer: ViewerMode,
    viewer_frame: ViewerFrame,
    last_source: ViewerMode,
    source_media: Option<MediaId>,
    source_generator: Option<SourceGenerator>,
    source_compound: Option<TimelineId>,
    source_loaded_timeline: Option<TimelineId>,
    source_timeline: Option<TimelineSource>,
    generator_position: i64,
    source_grid: Arc<SourceGrid>,
    multi_marks: Marks,
    multi_alone: bool,
    multicam: bool,
    angle_tracks: AngleTracks,
    multicam_grid: MulticamGrid,
    multicam_page: u32,
    multicam_held: Option<TimelineId>,
    multi_bin: Option<String>,
    multi_position: i64,
    multi_media: Option<MediaId>,
    source_content: Option<SourceContent>,
    source_positions: Lru<Shown, i64, POSITIONS_KEPT>,
    tape_position: i64,
    tape: Arc<Vec<TapeEntry>>,
    tape_media: Option<MediaId>,
    source_cache: Option<SourceCache>,
    video_only: bool,
    audio_only: bool,
    edit_only_rev: u64,
    source_controls: SourceControls,
    source_controls_rev: u64,
    clipboard: clipboard::Clipboard,
    copies: u64,
}

impl WorkspaceOwner {
    pub(in crate::live) fn new() -> Self {
        Self {
            selection: Selection::default(),
            pool: PoolView::default(),
            playheads: Lru::new(),
            open_timeline: None,
            timeline_open_seq: 0,
            viewer: ViewerMode::Timeline,
            viewer_frame: ViewerFrame::Page,
            last_source: ViewerMode::SourceClip,
            source_media: None,
            source_generator: None,
            source_compound: None,
            source_loaded_timeline: None,
            source_timeline: None,
            generator_position: 0,
            source_grid: Default::default(),
            multi_marks: Default::default(),
            multi_alone: false,
            multicam: false,
            angle_tracks: Default::default(),
            multicam_grid: Default::default(),
            multicam_page: 1,
            multicam_held: None,
            multi_bin: None,
            multi_position: 0,
            multi_media: None,
            source_content: None,
            source_positions: Lru::new(),
            tape_position: 0,
            tape: Arc::new(Vec::new()),
            tape_media: None,
            source_cache: None,
            video_only: false,
            audio_only: false,
            edit_only_rev: 0,
            source_controls: SourceControls::default(),
            source_controls_rev: 0,
            clipboard: clipboard::Clipboard::default(),
            copies: 0,
        }
    }

    pub(in crate::live) fn reset_for_project(&mut self) {
        self.selection = Selection::default();
        self.source_media = None;
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.source_timeline = None;
        self.generator_position = 0;
        self.multi_marks = Default::default();
        self.multi_alone = false;
        self.multi_bin = None;
        self.multi_position = 0;
        self.multi_media = None;
        self.source_content = None;
        self.source_positions.clear();
        self.tape_position = 0;
        self.source_cache = None;
    }

    pub(in crate::live) fn clear_playheads(&mut self) {
        self.playheads.clear();
        self.open_timeline = None;
    }

    pub(in crate::live) fn retime_playheads(
        &mut self,
        retimed: &[(TimelineId, Rational, Rational)],
    ) {
        if retimed.is_empty() {
            return;
        }
        let held: Vec<(SheetKey, i64)> = self
            .playheads
            .iter()
            .map(|(key, &at)| (key.clone(), at))
            .collect();
        let moved = |key: &SheetKey| {
            let id = key.timeline.filter(|_| key.path.is_empty())?;
            retimed
                .iter()
                .find(|(t, _, _)| *t == id)
                .map(|(_, a, b)| (*a, *b))
        };
        if held.iter().any(|(key, _)| moved(key).is_some()) {
            for (key, at) in held {
                let at = moved(&key).map_or(at, |(a, b)| rescale(at, a, b));
                self.playheads.insert(key, at);
            }
        }
    }

    pub(in crate::live) fn switch_playhead(
        &mut self,
        path: &Path,
        sheet_key: Option<SheetKey>,
        timeline_exists: impl Fn(TimelineId) -> bool,
        current_pos: i64,
    ) -> Option<i64> {
        let now = sheet_key.clone().map(|id| (path.to_path_buf(), id));
        if self
            .open_timeline
            .as_ref()
            .is_some_and(|(at, _)| at != path)
        {
            self.playheads.clear();
        }
        let stale: Vec<SheetKey> = self
            .playheads
            .iter()
            .filter_map(|(key, _)| {
                let keep = !key.path.is_empty()
                    || sheet_key.as_ref() == Some(key)
                    || key.timeline.is_some_and(&timeline_exists);
                (!keep).then(|| key.clone())
            })
            .collect();
        for id in stale {
            self.playheads.remove(&id);
        }
        if now == self.open_timeline {
            return None;
        }
        let was = std::mem::replace(&mut self.open_timeline, now.clone());
        let same_project = was.as_ref().is_some_and(|(at, _)| at == path);
        if let Some((_, old)) = was.filter(|_| same_project) {
            self.playheads.insert(old, current_pos);
        }
        if same_project {
            self.selection.items.clear();
            self.selection.thumbnails.clear();
            self.selection.ranges.clear();
        }
        let (_, id) = now?;
        same_project.then(|| self.playheads.get(&id).copied().unwrap_or(0))
    }

    pub(in crate::live) fn insert_playhead(&mut self, key: SheetKey, pos: i64) {
        self.playheads.insert(key, pos);
    }

    pub(in crate::live) fn bump_timeline_open_seq(&mut self) {
        self.timeline_open_seq += 1;
        self.selection.ranges.clear();
    }

    pub(in crate::live) fn prune_for_project(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> (bool, bool, bool) {
        let in_pool = |m: &MediaId| p.media(*m).is_some_and(|m| !m.removed);
        self.selection.media.retain(in_pool);
        self.selection
            .thumbnails
            .retain(|&c| p.clip(sheet_id, c).is_some());
        self.selection.stills.retain(|s| p.still(*s).is_some());
        if self.source_media.as_ref().is_some_and(|m| !in_pool(m)) {
            self.source_media = None;
        }
        let compound_open = self.source_compound.is_some();
        if self
            .source_compound
            .is_some_and(|k| p.pooled_compound(k).is_none())
        {
            self.source_compound = None;
        }
        let source_timeline_open = self.source_loaded_timeline.is_some();
        if self
            .source_loaded_timeline
            .is_some_and(|id| p.find_timeline(id).is_none())
        {
            self.source_loaded_timeline = None;
        }
        (
            compound_open,
            source_timeline_open,
            self.source_generator.is_some(),
        )
    }

    pub(in crate::live) fn set_source_timeline_marks(&mut self, marks: Marks) {
        if let Some(t) = &mut self.source_timeline {
            t.marks = marks;
        }
    }

    pub(in crate::live) fn selection(&self) -> &Selection {
        &self.selection
    }

    pub(in crate::live) fn set_selection_clips(&mut self, clips: Vec<ClipId>) {
        self.set_selection_items(Some(clips), None);
    }

    fn set_selection_items(&mut self, clips: Option<Vec<ClipId>>, cues: Option<Vec<CueId>>) {
        let items = &self.selection.items;
        let clips = clips.unwrap_or_else(|| items.clips().to_vec());
        let cues = cues.unwrap_or_else(|| items.cues().to_vec());
        self.selection.items = items.with(clips, cues);
    }

    pub(in crate::live) fn deselect_deleted(&mut self, deleted: &[ChangedId]) {
        let gone: HashSet<KeyHolder> = (deleted.iter())
            .filter_map(|id| match *id {
                ChangedId::Clip(id) => Some(KeyHolder::Clip(id)),
                ChangedId::Cue(id) => Some(KeyHolder::Cue(id)),
                _ => None,
            })
            .filter(|id| self.selection.items.contains(id))
            .collect();
        if !gone.is_empty() {
            self.selection.items.retain(|id| !gone.contains(&id));
        }
    }

    pub(in crate::live) fn deselect_missing(&mut self, p: &Project, sheet_id: &SheetId) {
        self.selection.items.retain(|id| match id {
            KeyHolder::Clip(id) => p.any_clip(sheet_id, id).is_some(),
            KeyHolder::Cue(id) => p.cue(sheet_id, id).is_some(),
        });
    }

    pub(in crate::live) fn clear_selection_ranges(&mut self) {
        self.selection.ranges.clear();
    }

    pub(in crate::live) fn update_selection(
        &mut self,
        clips: Option<Vec<ClipId>>,
        cues: Option<Vec<CueId>>,
        media: Option<Vec<MediaId>>,
        thumbnails: Option<Vec<ClipId>>,
        stills: Option<Vec<StillId>>,
        ranges: Option<Vec<FrameRange>>,
    ) {
        let clear_ranges = ranges.is_none() && (clips.is_some() || cues.is_some());
        if clips.is_some() || cues.is_some() {
            self.set_selection_items(clips, cues);
        }
        if let Some(m) = media {
            self.selection.media = m;
        }
        if let Some(mut t) = thumbnails {
            let mut seen = HashSet::new();
            t.retain(|&c| seen.insert(c));
            self.selection.thumbnails = t;
        }
        if let Some(s) = stills {
            let mut seen = HashSet::new();
            self.selection.stills = s.into_iter().filter(|id| seen.insert(*id)).collect();
        }
        if let Some(ranges) = ranges {
            self.selection.ranges = ranges;
        } else if clear_ranges {
            self.selection.ranges.clear();
        }
    }

    pub(in crate::live) fn pool(&self) -> &PoolView {
        &self.pool
    }

    pub(in crate::live) fn normalize_pool_bin(&mut self, p: &Project) {
        while !self.pool.bin.is_empty() && !p.bins.contains(&self.pool.bin) {
            let parent = self.pool.bin.rsplit_once('/').map_or("", |(a, _)| a);
            self.pool.bin = parent.to_string();
        }
    }

    pub(in crate::live) fn set_pool(
        &mut self,
        bin: Option<String>,
        sort: Option<vidcut_commands::PoolSort>,
        descending: Option<bool>,
        view: Option<vidcut_commands::PoolMode>,
        search: Option<String>,
    ) {
        if let Some(b) = bin {
            self.pool.bin = b;
        }
        if let Some(s) = sort {
            self.pool.sort = s;
        }
        if let Some(d) = descending {
            self.pool.descending = d;
        }
        if let Some(v) = view {
            self.pool.view = v;
        }
        if let Some(s) = search {
            self.pool.search = s;
        }
    }

    pub(in crate::live) fn rename_pool_bin(&mut self, from: &str, to: &str) {
        if let Some(rest) = self.pool.bin.strip_prefix(from)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            self.pool.bin = format!("{to}{rest}");
        }
    }

    pub(in crate::live) fn set_pool_bin_if_changed(&mut self, bin: &str) -> bool {
        if self.pool.bin == bin {
            return false;
        }
        self.pool.bin = bin.to_string();
        true
    }

    pub(in crate::live) fn source_cache_matches(&self, p: &Project) -> bool {
        self.source_cache.as_ref().is_some_and(|c| {
            !c.multi_tape
                && c.pool == self.pool
                && c.project.media == p.media
                && c.project.bins == p.bins
                && c.project.settings == p.settings
                && c.project.flat_settings() == p.flat_settings()
        })
    }

    pub(in crate::live) fn store_source_cache(
        &mut self,
        project: Arc<Project>,
        tape: Vec<TapeEntry>,
        source_grid: SourceGrid,
    ) {
        self.tape = Arc::new(tape);
        self.source_grid = Arc::new(source_grid);
        self.source_cache = Some(SourceCache {
            project,
            pool: self.pool.clone(),
            multi_tape: false,
        });
    }

    pub(in crate::live) fn set_multi_tape(&mut self, entries: Vec<TapeEntry>) {
        self.tape = Arc::new(entries);
        if let Some(c) = &mut self.source_cache {
            c.multi_tape = true;
        }
    }

    pub(in crate::live) fn sync_multi_bin(&mut self) {
        if self.multi_bin.as_ref() != Some(&self.pool.bin) {
            self.multi_bin = Some(self.pool.bin.clone());
            self.multi_marks = Default::default();
            self.multi_alone = false;
            self.multi_position = 0;
            self.multi_media = None;
            if self.last_source == ViewerMode::MultiSource {
                self.source_media = None;
            }
        }
    }

    pub(in crate::live) fn refresh_generator_frames(&mut self, frames: i64) {
        if let Some(g) = &mut self.source_generator {
            g.frames = frames;
            g.marks.mark_in = g.marks.mark_in.filter(|&i| i < g.frames);
            g.marks.mark_out = g.marks.mark_out.filter(|&o| o <= g.frames);
        }
    }

    pub(in crate::live) fn viewer(&self) -> ViewerMode {
        self.viewer
    }

    pub(in crate::live) fn viewer_frame(&self) -> ViewerFrame {
        self.viewer_frame
    }

    pub(in crate::live) fn set_viewer_frame(&mut self, frame: ViewerFrame) {
        self.viewer_frame = frame;
    }

    pub(in crate::live) fn last_source(&self) -> ViewerMode {
        self.last_source
    }

    pub(in crate::live) fn source_media(&self) -> Option<MediaId> {
        self.source_media
    }

    pub(in crate::live) fn source_generator(&self) -> Option<&SourceGenerator> {
        self.source_generator.as_ref()
    }

    pub(in crate::live) fn source_compound(&self) -> Option<TimelineId> {
        self.source_compound
    }

    pub(in crate::live) fn source_loaded_timeline(&self) -> Option<TimelineId> {
        self.source_loaded_timeline
    }

    pub(in crate::live) fn source_timeline(&self) -> Option<&TimelineSource> {
        self.source_timeline.as_ref()
    }

    pub(in crate::live) fn source_grid(&self) -> &Arc<SourceGrid> {
        &self.source_grid
    }

    pub(in crate::live) fn tape(&self) -> &Arc<Vec<TapeEntry>> {
        &self.tape
    }

    pub(in crate::live) fn source_content(&self) -> Option<&SourceContent> {
        self.source_content.as_ref()
    }

    pub(in crate::live) fn set_source_content(&mut self, content: Option<SourceContent>) {
        self.source_content = content;
    }

    pub(in crate::live) fn clear_source_timeline(&mut self) {
        self.source_timeline = None;
    }

    pub(in crate::live) fn ensure_multi_media(&mut self) {
        if self
            .source_media
            .is_none_or(|m| self.source_grid.camera_of(m).is_none())
        {
            self.source_media = self
                .source_grid
                .cameras
                .first()
                .and_then(|c| c.files.first())
                .map(|f| f.media);
        }
    }

    pub(in crate::live) fn desired_source_content(&self) -> Option<SourceContent> {
        Some(match self.last_source {
            ViewerMode::SourceTape => SourceContent::Tape,
            ViewerMode::MultiSource => SourceContent::Multi(self.pool.bin.clone()),
            _ => match (
                &self.source_media,
                &self.source_compound,
                &self.source_loaded_timeline,
                &self.source_generator,
            ) {
                (Some(m), _, _, _)
                    if self
                        .source_timeline
                        .as_ref()
                        .is_some_and(|t| t.timeline.is_none() && t.media == Some(*m)) =>
                {
                    SourceContent::TimelineClip(*m)
                }
                (Some(m), _, _, _) => SourceContent::Clip(*m),
                (None, Some(k), _, _) => SourceContent::Compound(*k),
                (None, None, Some(t), _)
                    if self
                        .source_timeline
                        .as_ref()
                        .is_some_and(|s| s.timeline == Some(*t)) =>
                {
                    SourceContent::TimelineNestedClip(*t)
                }
                (None, None, Some(t), _) => SourceContent::Timeline(*t),
                (None, None, None, Some(_)) => SourceContent::Generator,
                (None, None, None, None) => return None,
            },
        })
    }

    pub(in crate::live) fn source_position_for(&self, want: &SourceContent) -> i64 {
        match want {
            SourceContent::Tape => self.tape_position,
            SourceContent::Multi(_) => self.multi_position,
            SourceContent::Clip(m) => self
                .source_positions
                .peek(&Shown::Media(*m))
                .copied()
                .unwrap_or(0),
            SourceContent::Compound(k) => self
                .source_positions
                .peek(&Shown::Compound(*k))
                .copied()
                .unwrap_or(0),
            SourceContent::Timeline(id) => self
                .source_positions
                .peek(&Shown::Timeline(*id))
                .copied()
                .unwrap_or(0),
            SourceContent::TimelineClip(_) | SourceContent::TimelineNestedClip(_) => {
                self.source_timeline.as_ref().map_or(0, |t| t.position)
            }
            SourceContent::Generator => self.generator_position,
        }
    }

    pub(in crate::live) fn peek_source_position(&self, key: &Shown) -> i64 {
        self.source_positions.peek(key).copied().unwrap_or(0)
    }

    pub(in crate::live) fn set_source_position(&mut self, key: Shown, pos: i64) {
        self.source_positions.insert(key, pos);
    }

    pub(in crate::live) fn stash_source_position(&mut self, pos: i64) {
        match &self.source_content {
            Some(SourceContent::Clip(m)) => {
                self.source_positions.insert(Shown::Media(*m), pos);
            }
            Some(SourceContent::Compound(k)) => {
                self.source_positions.insert(Shown::Compound(*k), pos);
            }
            Some(SourceContent::Timeline(id)) => {
                self.source_positions.insert(Shown::Timeline(*id), pos);
            }
            Some(SourceContent::TimelineClip(m)) => {
                if let Some(t) = self
                    .source_timeline
                    .as_mut()
                    .filter(|t| t.timeline.is_none() && t.media == Some(*m))
                {
                    t.position = pos;
                }
            }
            Some(SourceContent::TimelineNestedClip(id)) => {
                if let Some(t) = self
                    .source_timeline
                    .as_mut()
                    .filter(|t| t.timeline == Some(*id))
                {
                    t.position = pos;
                }
            }
            Some(SourceContent::Tape) => self.tape_position = pos,
            Some(SourceContent::Multi(bin)) if *bin == self.pool.bin => self.multi_position = pos,
            Some(SourceContent::Generator) => self.generator_position = pos,
            Some(SourceContent::Multi(_)) | None => {}
        }
    }

    pub(in crate::live) fn sync_tape_media(&mut self, under: Option<MediaId>) -> bool {
        if under == self.tape_media {
            return false;
        }
        self.tape_media = under;
        if let Some(m) = under {
            self.selection.media = vec![m];
            return true;
        }
        false
    }

    pub(in crate::live) fn clear_tape_media(&mut self) {
        self.tape_media = None;
    }

    pub(in crate::live) fn set_camera_media(&mut self, media: MediaId) -> bool {
        if self.source_media == Some(media) {
            return false;
        }
        self.source_media = Some(media);
        self.selection.media = vec![media];
        true
    }

    pub(in crate::live) fn multi_alone(&self) -> bool {
        self.multi_alone
    }

    pub(in crate::live) fn set_multi_alone(&mut self, alone: bool) {
        self.multi_alone = alone;
    }

    pub(in crate::live) fn multi_marks(&self) -> &Marks {
        &self.multi_marks
    }

    pub(in crate::live) fn pick_angle(&mut self, media: MediaId) {
        self.source_media = Some(media);
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.multi_media = Some(media);
        self.selection.media = vec![media];
    }

    pub(in crate::live) fn switch_viewer_mode(&mut self, mode: ViewerMode) -> (bool, bool) {
        if mode == self.viewer && (!mode.is_source() || mode == self.last_source) {
            return (false, false);
        }
        let opens_grid = mode == ViewerMode::MultiSource && self.last_source != mode;
        let leaves_clip = matches!(mode, ViewerMode::SourceTape | ViewerMode::MultiSource)
            && self.last_source != mode;
        if self.last_source == ViewerMode::MultiSource && mode.is_source() {
            self.multi_media = self.source_media;
        }
        if leaves_clip {
            self.source_loaded_timeline = None;
        }
        if opens_grid {
            self.source_media = self.multi_media;
            self.source_generator = None;
            self.source_compound = None;
        }
        self.viewer = mode;
        if mode.is_source() {
            self.last_source = mode;
        }
        (true, opens_grid)
    }

    pub(in crate::live) fn select_source_media(&mut self) -> bool {
        if let Some(active) = self.source_media {
            self.selection.media = vec![active];
            true
        } else {
            false
        }
    }

    pub(in crate::live) fn show_source_media(&mut self, media: MediaId, position: Option<i64>) {
        self.source_timeline = None;
        if let Some(pos) = position {
            self.source_positions.insert(Shown::Media(media), pos);
        }
        self.source_media = Some(media);
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
    }

    pub(in crate::live) fn show_source_timeline_clip(
        &mut self,
        source: TimelineSource,
        media: Option<MediaId>,
        timeline: Option<TimelineId>,
    ) {
        self.source_timeline = Some(source);
        self.source_media = media;
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = timeline;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
    }

    pub(in crate::live) fn show_source_compound(&mut self, id: TimelineId, position: Option<i64>) {
        if let Some(pos) = position {
            self.source_positions.insert(Shown::Compound(id), pos);
        }
        self.source_media = None;
        self.source_generator = None;
        self.source_loaded_timeline = None;
        self.source_compound = Some(id);
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
    }

    pub(in crate::live) fn show_source_timeline(&mut self, id: TimelineId, position: Option<i64>) {
        if let Some(pos) = position {
            self.source_positions.insert(Shown::Timeline(id), pos);
        }
        self.source_media = None;
        self.source_generator = None;
        self.source_compound = None;
        self.source_timeline = None;
        self.source_loaded_timeline = Some(id);
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
    }

    pub(in crate::live) fn show_source_generator(
        &mut self,
        generator: SourceGenerator,
        position: i64,
    ) {
        self.source_media = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.source_generator = Some(generator);
        self.generator_position = position;
        self.source_content = None;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
    }

    pub(in crate::live) fn complete_timeline_swap(&mut self, open_tid: TimelineId) {
        self.source_media = None;
        self.source_compound = None;
        self.source_generator = None;
        self.source_timeline = None;
        self.source_loaded_timeline = Some(open_tid);
    }

    pub(in crate::live) fn is_plain_source_timeline(&self) -> bool {
        self.last_source == ViewerMode::SourceClip
            && self.source_media.is_none()
            && self.source_compound.is_none()
            && self.source_generator.is_none()
    }

    pub(in crate::live) fn open_compound(&self) -> Option<TimelineId> {
        self.source_compound
            .filter(|_| self.viewer == ViewerMode::SourceClip && self.source_media.is_none())
    }

    pub(in crate::live) fn open_timeline_clip(&self) -> Option<&TimelineSource> {
        self.source_timeline.as_ref().filter(|t| {
            self.viewer == ViewerMode::SourceClip
                && match t.timeline {
                    Some(id) => {
                        self.source_media.is_none()
                            && self.source_compound.is_none()
                            && self.source_generator.is_none()
                            && self.source_loaded_timeline == Some(id)
                    }
                    None => self.source_media.is_some() && self.source_media == t.media,
                }
        })
    }

    pub(in crate::live) fn open_source_timeline(&self) -> Option<TimelineId> {
        self.source_loaded_timeline.filter(|_| {
            self.viewer == ViewerMode::SourceClip
                && self.source_media.is_none()
                && self.source_compound.is_none()
                && self.source_generator.is_none()
                && self.open_timeline_clip().is_none()
        })
    }

    pub(in crate::live) fn viewer_marks(&self) -> Marks {
        let clip = self.open_timeline_clip().is_some();
        match (&self.source_generator, &self.source_timeline) {
            (Some(g), _) if self.viewer == ViewerMode::SourceClip => g.marks.clone(),
            (_, Some(t)) if clip => t.marks.clone(),
            _ => self.multi_marks.clone(),
        }
    }

    pub(in crate::live) fn set_viewer_marks(&mut self, marks: Marks) {
        let clip = self.open_timeline_clip().is_some();
        match (&mut self.source_generator, &mut self.source_timeline) {
            (Some(g), _) if self.viewer == ViewerMode::SourceClip => g.marks = marks,
            (_, Some(t)) if clip => t.marks = marks,
            _ => self.multi_marks = marks,
        }
    }

    pub(in crate::live) fn set_angle_tracks(&mut self, tracks: AngleTracks) {
        self.angle_tracks = tracks;
    }

    pub(in crate::live) fn angle_tracks(&self) -> AngleTracks {
        self.angle_tracks
    }

    pub(in crate::live) fn set_multicam(&mut self, on: bool) {
        self.multicam = on;
    }

    pub(in crate::live) fn multicam(&self) -> bool {
        self.multicam
    }

    pub(in crate::live) fn end_multicam(&mut self) -> bool {
        if !self.multicam {
            return false;
        }
        self.multicam = false;
        true
    }

    pub(in crate::live) fn multicam_grid(&self) -> MulticamGrid {
        self.multicam_grid
    }

    pub(in crate::live) fn set_multicam_grid(
        &mut self,
        grid: MulticamGrid,
        angles: u32,
        held: Option<TimelineId>,
    ) {
        let first = (self.shown_page(held, angles) - 1) as usize * self.multicam_grid.cells(angles);
        self.multicam_grid = grid;
        self.multicam_page = (first / grid.cells(angles)) as u32 + 1;
    }

    pub(in crate::live) fn set_multicam_page(&mut self, page: u32) {
        self.multicam_page = page;
    }

    pub(in crate::live) fn follow_page(&mut self, held: Option<TimelineId>) {
        if held != self.multicam_held {
            self.multicam_held = held;
            self.multicam_page = 1;
        }
    }

    pub(in crate::live) fn shown_page(&self, held: Option<TimelineId>, angles: u32) -> u32 {
        let pages = self.multicam_grid.pages(angles);
        let page = match held == self.multicam_held {
            true => self.multicam_page,
            false => 1,
        };
        page.clamp(1, pages)
    }

    pub(in crate::live) fn video_only(&self) -> bool {
        self.video_only
    }

    pub(in crate::live) fn audio_only(&self) -> bool {
        self.audio_only
    }

    pub(in crate::live) fn set_edit_only(&mut self, video: bool, audio: bool) {
        self.video_only = video;
        self.audio_only = audio;
        self.edit_only_rev = self.edit_only_rev.saturating_add(1);
    }

    pub(in crate::live) fn source_controls(&self) -> &SourceControls {
        &self.source_controls
    }

    pub(in crate::live) fn set_source_controls(&mut self, controls: SourceControls) {
        self.source_controls = controls;
        self.source_controls_rev = self.source_controls_rev.saturating_add(1);
    }

    pub(in crate::live) fn next_copy(&mut self) -> u64 {
        self.copies += 1;
        self.copies
    }

    pub(in crate::live) fn set_copied_clips(
        &mut self,
        clips: Copied<Vec<TrackClip>>,
        copied_at: Option<i64>,
        compounds: Vec<NamedCompound>,
        shown: Option<Arc<CopiedClip>>,
    ) {
        self.clipboard.set_clips(clips, copied_at, compounds, shown);
    }

    pub(in crate::live) fn set_copied_cues(&mut self, cues: Copied<Vec<TrackCue>>) {
        self.clipboard.set_cues(cues);
    }

    pub(in crate::live) fn set_copied_keys(&mut self, keys: Copied<Vec<CopiedKey>>) {
        self.clipboard.set_keys(keys);
    }

    pub(in crate::live) fn set_copied_automation(
        &mut self,
        track: TrackOrVca,
        line: Copied<CopiedLine>,
    ) {
        self.clipboard.set_automation(track, line);
    }

    pub(in crate::live) fn set_copied_node(&mut self, node: Copied<CopiedNode>) {
        self.clipboard.set_node(node);
    }

    pub(in crate::live) fn set_copied_grade(&mut self, grade: Copied<Grade>) {
        self.clipboard.set_grade(grade);
    }

    pub(in crate::live) fn set_copied_window(&mut self, window: GradeWindow) {
        self.clipboard.set_window(window);
    }

    pub(in crate::live) fn paste_clips_or_cues(&self) -> Option<PasteClipsOrCues> {
        self.clipboard.paste_clips_or_cues()
    }

    pub(in crate::live) fn paste_clips(
        &self,
    ) -> Option<(Option<Vec<TrackClip>>, Option<Rational>)> {
        self.clipboard.paste_clips()
    }

    pub(in crate::live) fn paste_keys(&self) -> Option<(Option<Vec<CopiedKey>>, Option<Rational>)> {
        self.clipboard.paste_keys()
    }

    pub(in crate::live) fn paste_automation(
        &self,
    ) -> Option<(Option<CopiedLine>, Option<Rational>)> {
        self.clipboard.paste_automation()
    }

    pub(in crate::live) fn paste_node(&self) -> Option<(Option<CopiedNode>, Option<Rational>)> {
        self.clipboard.paste_node()
    }

    pub(in crate::live) fn paste_grade(&self) -> Option<(Option<Grade>, Option<Rational>)> {
        self.clipboard.paste_grade()
    }

    pub(in crate::live) fn paste_window(&self) -> Option<GradeWindow> {
        self.clipboard.paste_window()
    }

    pub(in crate::live) fn clipboard_clips(&self) -> usize {
        self.clipboard.clips()
    }

    pub(in crate::live) fn clipboard_cues(&self) -> usize {
        self.clipboard.cues()
    }

    pub(in crate::live) fn clipboard_keys(&self) -> usize {
        self.clipboard.keys()
    }

    pub(in crate::live) fn clipboard_automation(&self) -> Option<(&TrackOrVca, &CopiedLine)> {
        self.clipboard.automation()
    }

    pub(in crate::live) fn has_copied_node(&self) -> bool {
        self.clipboard.has_node()
    }

    pub(in crate::live) fn has_copied_grade(&self) -> bool {
        self.clipboard.has_grade()
    }

    pub(in crate::live) fn copied_window_kind(&self) -> Option<WindowKind> {
        self.clipboard.window_kind()
    }

    pub(in crate::live) fn snapshot_part(&self) -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            viewer: self.viewer,
            viewer_frame: self.viewer_frame,
            last_source: self.last_source,
            source_media: self.source_media,
            source_generator: self.source_generator.clone(),
            source_compound: self.source_compound,
            source_loaded_timeline: self.source_loaded_timeline,
            timeline_open_seq: self.timeline_open_seq,
            source_timeline: self.source_timeline.clone(),
            playheads: Arc::new(
                self.playheads
                    .iter()
                    .map(|(k, &v)| (k.clone(), v))
                    .collect(),
            ),
            source_grid: self.source_grid.clone(),
            multi_marks: self.multi_marks.clone(),
            multi_alone: self.multi_alone,
            multicam: self.multicam,
            angle_tracks: self.angle_tracks,
            multicam_grid: self.multicam_grid,
            tape: self.tape.clone(),
            selection: self.selection.clone(),
            pool: self.pool.clone(),
            clipboard: self.clipboard.clips(),
            copied_clip: self.clipboard.shown(),
            key_clipboard: self.clipboard.keys(),
            automation_clipboard: self
                .clipboard
                .automation()
                .map(|(t, c)| (*t, c.param, c.params())),
            node_clipboard: self.clipboard.has_node(),
            grade_clipboard: self.clipboard.has_grade(),
            window_clipboard: self.clipboard.window_kind(),
            video_only: self.video_only,
            audio_only: self.audio_only,
            edit_only_rev: self.edit_only_rev,
            source_controls: self.source_controls.clone(),
            source_controls_rev: self.source_controls_rev,
        }
    }
}
