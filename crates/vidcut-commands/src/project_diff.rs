use std::collections::{BTreeMap, HashMap, HashSet};

use crate::Changes;
use crate::steps::{Span, clip_on, cues, cut, merged, transitions_on};
use vidcut_project::edited::{self, Of};
use vidcut_project::model::{
    AlbumId, AnyTrackId, Canvas, ChangedId, ClipId, ColorGroupId, Compound, Contents, Cue, CueId,
    MarkerId, Media, MediaId, Project, RenderJobId, SheetId, StillId, SubtitleTrack,
    SubtitleTrackId, SyncGroupId, Timeline, TimelineId, TrackId, Tracks, Transition, TransitionId,
};
use vidcut_project::nesting;
use vidcut_project::shared::SharedVec;
use vidcut_project::time::Rational;

#[derive(Debug, Clone, Default)]
pub struct ProjectDiff {
    pub is_empty: bool,
    pub meta_changed: bool,
    pub rev_changed: bool,
    pub settings_changed: bool,
    pub flat_settings_changed: bool,
    pub bins_changed: bool,
    pub open_sheet_changed: bool,
    pub sheet_key_changed: bool,
    pub color_groups_changed: bool,
    pub shared_nodes_changed: bool,
    pub groups_changed: bool,
    pub stills_changed: bool,
    pub albums_changed: bool,
    pub recent_changed: bool,
    pub compound_path_changed: bool,
    pub tape_marks_changed: bool,
    pub next_id_changed: bool,
    pub speakers_changed: bool,
    pub queue_changed: bool,
    pub memories_changed: bool,
    pub ground_changed: bool,
    pub media: MediaDiff,
    pub groups: ListDiff<SyncGroupId>,
    pub queue: ListDiff<RenderJobId>,
    pub stills: ListDiff<StillId>,
    pub albums: ListDiff<AlbumId>,
    pub shared_nodes: ListDiff<u64>,
    pub color_groups: ListDiff<ColorGroupId>,
    pub memories: ListDiff<char>,
    pub timelines: SheetListDiff<TimelineId>,
    pub compounds: SheetListDiff<TimelineId>,
    pub draft: Option<SheetDiff>,
    pub changes: Changes,
    pub places: (Vec<ClipId>, Vec<Span>),
    pub retimed: Vec<(TimelineId, Rational, Rational)>,
}

#[derive(Debug, Clone)]
pub struct ListDiff<Id> {
    pub added: Vec<(Id, usize)>,
    pub removed: Vec<(Id, usize)>,
    pub modified: Vec<(Id, usize, usize)>,
    pub order: Option<(Vec<Id>, Vec<Id>)>,
}

impl<Id> Default for ListDiff<Id> {
    fn default() -> Self {
        Self {
            added: Vec::new(),
            removed: Vec::new(),
            modified: Vec::new(),
            order: None,
        }
    }
}

impl<Id> ListDiff<Id> {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.modified.is_empty()
            && self.order.is_none()
    }
}

#[derive(Debug, Clone, Default)]
pub struct MediaDiff {
    pub changed: bool,
    pub added: Vec<(MediaId, usize)>,
    pub modified: Vec<(MediaId, usize)>,
    pub modified_at: Vec<(MediaId, usize, usize)>,
    pub reordered: Vec<(MediaId, usize)>,
    pub removed: Vec<MediaId>,
    pub removed_at: Vec<(MediaId, usize)>,
    pub order: Option<(Vec<MediaId>, Vec<MediaId>)>,
}

#[derive(Debug, Clone)]
pub struct SheetListDiff<Id> {
    pub added: Vec<(Id, usize)>,
    pub removed: Vec<Id>,
    pub removed_at: Vec<(Id, usize)>,
    pub order: Option<(Vec<Id>, Vec<Id>)>,
    pub modified: Vec<SheetEntryDiff<Id>>,
}

impl<Id> Default for SheetListDiff<Id> {
    fn default() -> Self {
        Self {
            added: Vec::new(),
            removed: Vec::new(),
            removed_at: Vec::new(),
            order: None,
            modified: Vec::new(),
        }
    }
}

impl<Id> SheetListDiff<Id> {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.order.is_none()
            && self.modified.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct SheetEntryDiff<Id> {
    pub id: Id,
    pub old_ord: usize,
    pub ord: usize,
    pub meta_changed: bool,
    pub ord_changed: bool,
    pub sheet: Option<SheetDiff>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipEdit {
    pub id: ClipId,
    pub was: Option<(TrackId, usize)>,
    pub now: Option<(TrackId, usize)>,
    pub same_clip: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SheetDiff {
    pub tracks_changed: bool,
    pub tracks_added: Vec<(TrackId, usize)>,
    pub tracks_removed: Vec<TrackId>,
    pub tracks_meta_changed: Vec<(TrackId, usize)>,
    pub tracks_reordered: Vec<(TrackId, usize)>,
    pub layers_resized: Vec<TrackId>,
    pub clip_edits: Vec<ClipEdit>,
    pub clips_added: Vec<(ClipId, TrackId, usize)>,
    pub clips_modified: Vec<(ClipId, TrackId, usize)>,
    pub clips_moved: Vec<(ClipId, TrackId, usize, i64)>,
    pub clips_removed: Vec<ClipId>,
    pub transitions_changed: bool,
    pub tracks_transitions: Vec<(TrackId, ListDiff<TransitionId>)>,
    pub subtitles_changed: bool,
    pub subtitles_diff: ListDiff<SubtitleTrackId>,
    pub subtitles_added: Vec<(SubtitleTrackId, usize)>,
    pub subtitles_removed: Vec<SubtitleTrackId>,
    pub subtitles_meta_changed: Vec<(SubtitleTrackId, usize)>,
    pub subtitles_reordered: Vec<(SubtitleTrackId, usize)>,
    pub cues: Vec<(SubtitleTrackId, ListDiff<CueId>)>,
    pub cues_added: Vec<(SubtitleTrackId, CueId, usize)>,
    pub cues_modified: Vec<(SubtitleTrackId, CueId, usize)>,
    pub cues_reordered: Vec<(SubtitleTrackId, CueId, usize)>,
    pub cues_removed: Vec<(SubtitleTrackId, CueId)>,
    pub markers_changed: bool,
    pub markers: ListDiff<MarkerId>,
    pub marks_changed: bool,
    pub fps_changed: Option<(Rational, Rational)>,
    pub drop_frame_changed: bool,
    pub start_tc_changed: bool,
    pub own_changed: bool,
    pub buses_changed: bool,
    pub frames_changed: bool,
}

impl SheetDiff {
    pub fn is_empty(&self) -> bool {
        !self.tracks_changed
            && !self.subtitles_changed
            && !self.markers_changed
            && !self.marks_changed
            && self.fps_changed.is_none()
            && !self.drop_frame_changed
            && !self.start_tc_changed
            && !self.own_changed
            && !self.buses_changed
            && !self.frames_changed
    }

    pub(crate) fn closed_changed(&self) -> bool {
        self.tracks_changed || self.marks_changed || self.markers_changed || self.subtitles_changed
    }
}

pub fn compare(before: &Project, after: &Project) -> ProjectDiff {
    compare_on(before, &after.open_sheet(), after)
}

pub fn compare_on(before: &Project, sheet_id: &SheetId, after: &Project) -> ProjectDiff {
    let settings_changed = before.settings != after.settings;
    let flat_settings_changed = before.flat_settings() != after.flat_settings();
    let bins_changed = before.bins != after.bins;
    let color_groups = diff_list(&before.color_groups, &after.color_groups, |g| g.id);
    let color_groups_changed = !color_groups.is_empty();
    let shared_nodes = diff_list(&before.shared_nodes, &after.shared_nodes, |n| n.number);
    let shared_nodes_changed = !shared_nodes.is_empty();
    let groups = diff_list(&before.groups, &after.groups, |g| g.id);
    let groups_changed = !groups.is_empty();
    let stills = diff_list(&before.stills, &after.stills, |s| s.id);
    let stills_changed = !stills.is_empty();
    let albums = diff_list(&before.albums, &after.albums, |a| a.id);
    let albums_changed = !albums.is_empty();
    let recent_changed = before.recent != after.recent;
    let compound_path_changed = before.compound_path != after.compound_path;
    let tape_marks_changed = before.tape_marks != after.tape_marks;
    let next_id_changed = before.next_id != after.next_id;
    let speakers_changed = before.speakers != after.speakers;
    let queue = diff_list(&before.queue, &after.queue, |j| j.id);
    let queue_changed = !queue.is_empty();
    let memories = diff_list(&before.memories, &after.memories, |m| m.slot);
    let memories_changed = !memories.is_empty();
    let meta_changed = settings_changed
        || bins_changed
        || color_groups_changed
        || shared_nodes_changed
        || groups_changed
        || stills_changed
        || albums_changed
        || recent_changed
        || compound_path_changed
        || tape_marks_changed
        || next_id_changed
        || speakers_changed
        || queue_changed
        || memories_changed;
    let rev_changed = (before.rev, before.edited) != (after.rev, after.edited);
    let open_sheet_changed = before.open_sheet() != after.open_sheet();
    let sheet_key_changed = before.sheet_key() != after.sheet_key();
    let media = diff_media(before, after);
    let (timelines, retimed) = diff_timelines(before, after);
    let compounds = diff_compounds(before, after);
    let draft = diff_draft(before, after);
    let is_empty = !meta_changed
        && !media.changed
        && timelines.is_empty()
        && compounds.is_empty()
        && draft.is_none();
    let same_open = !sheet_key_changed && before.open_sheet() == *sheet_id;
    let ground_changed = before.open_sheet() != *sheet_id
        || after.open_sheet() != *sheet_id
        || media.changed
        || settings_changed
        || bins_changed
        || color_groups_changed
        || shared_nodes_changed
        || !timeline_own_same(before, after, &timelines)
        || !held_lengths_same(before, after, &timelines, &compounds)
        || !closed_kept(before, after, sheet_id, &timelines, &compounds, &draft);
    let changes = build_changes(
        before,
        sheet_id,
        after,
        same_open,
        &media,
        groups_changed,
        stills_changed || albums_changed,
        color_groups_changed,
    );
    let places = build_places(before, sheet_id, after, same_open);
    ProjectDiff {
        is_empty,
        meta_changed,
        rev_changed,
        settings_changed,
        flat_settings_changed,
        bins_changed,
        open_sheet_changed,
        sheet_key_changed,
        color_groups_changed,
        shared_nodes_changed,
        groups_changed,
        stills_changed,
        albums_changed,
        recent_changed,
        compound_path_changed,
        tape_marks_changed,
        next_id_changed,
        speakers_changed,
        queue_changed,
        memories_changed,
        ground_changed,
        media,
        groups,
        queue,
        stills,
        albums,
        shared_nodes,
        color_groups,
        memories,
        timelines,
        compounds,
        draft,
        changes,
        places,
        retimed,
    }
}

fn diff_list<Id, Item>(before: &[Item], after: &[Item], id_of: impl Fn(&Item) -> Id) -> ListDiff<Id>
where
    Id: Copy + Eq + std::hash::Hash,
    Item: PartialEq,
{
    if kept_slice(before, after) {
        return ListDiff::default();
    }
    let old_map: HashMap<Id, (usize, &Item)> = before
        .iter()
        .enumerate()
        .map(|(i, x)| (id_of(x), (i, x)))
        .collect();
    let keep: HashSet<Id> = after.iter().map(&id_of).collect();
    let mut out = ListDiff::default();
    let mut kept_before = Vec::new();
    for (i, item) in before.iter().enumerate() {
        let id = id_of(item);
        if keep.contains(&id) {
            kept_before.push(id);
        } else {
            out.removed.push((id, i));
        }
    }
    let mut kept_after = Vec::new();
    for (j, item) in after.iter().enumerate() {
        let id = id_of(item);
        match old_map.get(&id).copied() {
            None => out.added.push((id, j)),
            Some((i, old_item)) => {
                kept_after.push(id);
                if old_item != item {
                    out.modified.push((id, i, j));
                }
            }
        }
    }
    out.order = (kept_before != kept_after).then_some((kept_before, kept_after));
    out
}

fn diff_media(before: &Project, after: &Project) -> MediaDiff {
    if before.media.same(&after.media) {
        return MediaDiff::default();
    }
    let mut out = MediaDiff::default();
    let old_map: HashMap<MediaId, (usize, &Media)> = before
        .media
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id, (i, m)))
        .collect();
    let keep: HashSet<MediaId> = after.media.iter().map(|m| m.id).collect();
    let mut kept_before = Vec::new();
    for (i, m) in before.media.iter().enumerate() {
        if keep.contains(&m.id) {
            kept_before.push(m.id);
        } else {
            out.removed.push(m.id);
            out.removed_at.push((m.id, i));
        }
    }
    let mut kept_after = Vec::new();
    for (ord, m) in after.media.iter().enumerate() {
        match old_map.get(&m.id) {
            None => out.added.push((m.id, ord)),
            Some(&(old_ord, old_m)) => {
                kept_after.push(m.id);
                if old_m != m {
                    out.modified.push((m.id, ord));
                    out.modified_at.push((m.id, old_ord, ord));
                } else if old_ord != ord {
                    out.reordered.push((m.id, ord));
                }
            }
        }
    }
    out.order = (kept_before != kept_after).then_some((kept_before, kept_after));
    out.changed = !out.added.is_empty()
        || !out.modified.is_empty()
        || !out.reordered.is_empty()
        || !out.removed.is_empty()
        || out.order.is_some();
    out
}

fn timeline_meta_same(a: &Timeline, b: &Timeline) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.bin == b.bin
        && a.sheet.fps == b.sheet.fps
        && a.sheet.drop_frame == b.sheet.drop_frame
        && a.sheet.start_tc == b.sheet.start_tc
        && a.own == b.own
        && a.grade == b.grade
        && a.render == b.render
        && a.clip_filter == b.clip_filter
        && a.buses == b.buses
        && a.monitor == b.monitor
        && a.vcas == b.vcas
        && a.automation == b.automation
        && a.nested_end == b.nested_end
        && a.offline_ref == b.offline_ref
        && a.sheet.marks == b.sheet.marks
        && a.sheet.markers == b.sheet.markers
}

fn compound_meta_same(a: &Compound, b: &Compound) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.bin == b.bin
        && a.removed == b.removed
        && a.sequence_id == b.sequence_id
        && a.sheet.fps == b.sheet.fps
        && a.sheet.drop_frame == b.sheet.drop_frame
        && a.sheet.start_tc == b.sheet.start_tc
        && a.frames == b.frames
        && a.sheet.marks == b.sheet.marks
        && a.sheet.markers == b.sheet.markers
        && a.kept_otio == b.kept_otio
        && a.kept == b.kept
        && a.multicam == b.multicam
        && a.multicam_audio == b.multicam_audio
}

fn diff_timelines(
    before: &Project,
    after: &Project,
) -> (
    SheetListDiff<TimelineId>,
    Vec<(TimelineId, Rational, Rational)>,
) {
    let mut out = SheetListDiff::default();
    let mut retimed = Vec::new();
    if SharedVec::ptr_eq(&before.timelines, &after.timelines) {
        return (out, retimed);
    }
    let old_map: HashMap<TimelineId, (usize, &Timeline)> = before
        .timelines
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id, (i, t)))
        .collect();
    let keep: HashSet<TimelineId> = after.timelines.iter().map(|t| t.id).collect();
    let mut kept_before = Vec::new();
    for (i, t) in before.timelines.iter().enumerate() {
        if keep.contains(&t.id) {
            kept_before.push(t.id);
        } else {
            out.removed.push(t.id);
            out.removed_at.push((t.id, i));
        }
    }
    let mut kept_after = Vec::new();
    for (ord, new_t) in after.timelines.iter().enumerate() {
        let Some((old_ord, old_t)) = old_map.get(&new_t.id).copied() else {
            out.added.push((new_t.id, ord));
            continue;
        };
        kept_after.push(new_t.id);
        let ord_changed = old_ord != ord;
        let meta_changed = !timeline_meta_same(old_t, new_t);
        let fps_changed =
            (old_t.sheet.fps != new_t.sheet.fps).then_some((old_t.sheet.fps, new_t.sheet.fps));
        if let Some((a, b)) = fps_changed {
            retimed.push((new_t.id, a, b));
        }
        let mut sheet = diff_tracks(&old_t.sheet.tracks, &new_t.sheet.tracks);
        diff_subtitles(&mut sheet, &old_t.subtitles, &new_t.subtitles);
        sheet.markers = diff_list(&old_t.sheet.markers, &new_t.sheet.markers, |m| m.id);
        sheet.markers_changed = !sheet.markers.is_empty();
        sheet.marks_changed = old_t.sheet.marks != new_t.sheet.marks;
        sheet.fps_changed = fps_changed;
        sheet.drop_frame_changed = old_t.sheet.drop_frame != new_t.sheet.drop_frame;
        sheet.start_tc_changed = old_t.sheet.start_tc != new_t.sheet.start_tc;
        sheet.own_changed = old_t.own != new_t.own;
        sheet.buses_changed = old_t.buses != new_t.buses;
        let sheet = (!sheet.is_empty()).then_some(sheet);
        if ord_changed || meta_changed || sheet.is_some() {
            out.modified.push(SheetEntryDiff {
                id: new_t.id,
                old_ord,
                ord,
                meta_changed,
                ord_changed,
                sheet,
            });
        }
    }
    out.order = (kept_before != kept_after).then_some((kept_before, kept_after));
    (out, retimed)
}

fn diff_compounds(before: &Project, after: &Project) -> SheetListDiff<TimelineId> {
    let mut out = SheetListDiff::default();
    if SharedVec::ptr_eq(&before.compounds, &after.compounds) {
        return out;
    }
    let old_map: HashMap<TimelineId, (usize, &Compound)> = before
        .compounds
        .iter()
        .enumerate()
        .map(|(i, k)| (k.id, (i, k)))
        .collect();
    let keep: HashSet<TimelineId> = after.compounds.iter().map(|k| k.id).collect();
    let mut kept_before = Vec::new();
    for (i, k) in before.compounds.iter().enumerate() {
        if keep.contains(&k.id) {
            kept_before.push(k.id);
        } else {
            out.removed.push(k.id);
            out.removed_at.push((k.id, i));
        }
    }
    let mut kept_after = Vec::new();
    for (ord, new_k) in after.compounds.iter().enumerate() {
        let Some((old_ord, old_k)) = old_map.get(&new_k.id).copied() else {
            out.added.push((new_k.id, ord));
            continue;
        };
        kept_after.push(new_k.id);
        let ord_changed = old_ord != ord;
        let meta_changed = !compound_meta_same(old_k, new_k);
        let mut sheet = diff_tracks(&old_k.sheet.tracks, &new_k.sheet.tracks);
        sheet.markers = diff_list(&old_k.sheet.markers, &new_k.sheet.markers, |m| m.id);
        sheet.markers_changed = !sheet.markers.is_empty();
        sheet.marks_changed = old_k.sheet.marks != new_k.sheet.marks;
        sheet.fps_changed =
            (old_k.sheet.fps != new_k.sheet.fps).then_some((old_k.sheet.fps, new_k.sheet.fps));
        sheet.drop_frame_changed = old_k.sheet.drop_frame != new_k.sheet.drop_frame;
        sheet.start_tc_changed = old_k.sheet.start_tc != new_k.sheet.start_tc;
        sheet.frames_changed = old_k.frames != new_k.frames;
        let sheet = (!sheet.is_empty()).then_some(sheet);
        if ord_changed || meta_changed || sheet.is_some() {
            out.modified.push(SheetEntryDiff {
                id: new_k.id,
                old_ord,
                ord,
                meta_changed,
                ord_changed,
                sheet,
            });
        }
    }
    out.order = (kept_before != kept_after).then_some((kept_before, kept_after));
    out
}

fn diff_draft(before: &Project, after: &Project) -> Option<SheetDiff> {
    if before.draft == after.draft {
        return None;
    }
    let (old_s, new_s) = (&before.draft, &after.draft);
    let mut sheet = diff_tracks(&old_s.tracks, &new_s.tracks);
    diff_subtitles(&mut sheet, &old_s.subtitles, &new_s.subtitles);
    sheet.markers = diff_list(&old_s.markers, &new_s.markers, |m| m.id);
    sheet.markers_changed = !sheet.markers.is_empty();
    sheet.marks_changed = old_s.marks != new_s.marks;
    (!sheet.is_empty()).then_some(sheet)
}

fn track_meta_same(a: &vidcut_project::model::Head, b: &vidcut_project::model::Head) -> bool {
    a.id == b.id
        && a.kind == b.kind
        && a.locked == b.locked
        && a.muted == b.muted
        && a.solo == b.solo
        && a.solo_safe == b.solo_safe
        && a.volume_db == b.volume_db
        && a.voice_isolation == b.voice_isolation
        && a.dialogue_leveler == b.dialogue_leveler
        && a.duck == b.duck
        && a.inserts == b.inserts
        && a.effects_in == b.effects_in
        && a.effects_order == b.effects_order
        && a.trim_db == b.trim_db
        && a.polarity == b.polarity
        && a.equalizer == b.equalizer
        && a.dynamics == b.dynamics
        && a.pan == b.pan
        && a.pan_on == b.pan_on
        && a.video_enabled == b.video_enabled
        && a.format == b.format
        && a.outputs == b.outputs
        && a.sends == b.sends
        && a.vca == b.vca
        && a.automation == b.automation
        && a.automation_armed == b.automation_armed
        && a.name == b.name
        && a.sync_lock == b.sync_lock
        && a.auto_select == b.auto_select
        && a.color == b.color
        && a.position_lock == b.position_lock
        && a.transitions == b.transitions
        && a.render_cache == b.render_cache
        && a.monitor == b.monitor
        && a.adc == b.adc
}

fn diff_tracks(old: &Tracks, new: &Tracks) -> SheetDiff {
    let mut d = SheetDiff::default();
    if old.same(new) {
        return d;
    }
    for t in old.iter().filter(|t| new.index_of(t.id).is_none()) {
        d.tracks_removed.push(t.id);
    }
    for (ord, t) in new.iter().enumerate() {
        match old.index_of(t.id) {
            None => d.tracks_added.push((t.id, ord)),
            Some(old_ord) => {
                let old_t = old.at(old_ord);
                if old_t.head.transitions != t.head.transitions {
                    d.transitions_changed = true;
                    d.tracks_transitions.push((
                        t.id,
                        diff_list(&old_t.head.transitions, &t.head.transitions, |x| x.id),
                    ));
                }
                if old_t.head.layers.len() != t.head.layers.len() {
                    d.layers_resized.push(t.id);
                }
                if !track_meta_same(old_t.head, t.head) {
                    d.tracks_meta_changed.push((t.id, ord));
                } else if old_ord != ord {
                    d.tracks_reordered.push((t.id, ord));
                }
            }
        }
    }
    for e in new.edited(old) {
        let same_clip =
            matches!((e.was, e.now), (Some(was), Some(now)) if was.clip.same_clip(now.clip));
        if let Some(spot) = e.now.or(e.was) {
            d.clip_edits.push(ClipEdit {
                id: spot.clip.id,
                was: e.was.map(|s| (s.track, s.layer)),
                now: e.now.map(|s| (s.track, s.layer)),
                same_clip,
            });
        }
        match (e.was, e.now) {
            (Some(was), Some(now)) if was.clip.same_clip(now.clip) => {
                d.clips_moved
                    .push((now.clip.id, now.track, now.layer, now.clip.start));
            }
            (Some(_), Some(now)) => {
                d.clips_modified.push((now.clip.id, now.track, now.layer));
            }
            (None, Some(now)) => {
                d.clips_added.push((now.clip.id, now.track, now.layer));
            }
            (Some(was), None) => {
                d.clips_removed.push(was.clip.id);
            }
            (None, None) => {}
        }
    }
    d.tracks_changed = !d.tracks_added.is_empty()
        || !d.tracks_removed.is_empty()
        || !d.tracks_meta_changed.is_empty()
        || !d.tracks_reordered.is_empty()
        || !d.layers_resized.is_empty()
        || !d.clips_added.is_empty()
        || !d.clips_modified.is_empty()
        || !d.clips_moved.is_empty()
        || !d.clips_removed.is_empty()
        || d.transitions_changed;
    d
}

fn subtitle_meta_same(a: &SubtitleTrack, b: &SubtitleTrack) -> bool {
    a.name == b.name
        && a.language == b.language
        && a.shown == b.shown
        && a.destination == b.destination
        && a.locked == b.locked
        && a.style == b.style
}

fn diff_subtitles(
    d: &mut SheetDiff,
    old: &vidcut_project::model::Subtitles,
    new: &vidcut_project::model::Subtitles,
) {
    if old.same(new) {
        return;
    }
    let mut kept_before = Vec::new();
    for (i, s) in old.iter().enumerate() {
        if new.index_of(s.id).is_some() {
            kept_before.push(s.id);
        } else {
            d.subtitles_removed.push(s.id);
            d.subtitles_diff.removed.push((s.id, i));
        }
    }
    let mut kept_after = Vec::new();
    for (ord, new_s) in new.iter().enumerate() {
        let Some(old_ord) = old.index_of(new_s.id) else {
            d.subtitles_added.push((new_s.id, ord));
            d.subtitles_diff.added.push((new_s.id, ord));
            for (c_ord, c) in new_s.cues.iter().enumerate() {
                d.cues_added.push((new_s.id, c.id, c_ord));
            }
            continue;
        };
        kept_after.push(new_s.id);
        let old_s = &old[old_ord];
        let meta_changed = !subtitle_meta_same(old_s, new_s);
        if meta_changed {
            d.subtitles_meta_changed.push((new_s.id, ord));
        } else if old_ord != ord {
            d.subtitles_reordered.push((new_s.id, ord));
        }
        let mut cues_touched = false;
        if !SharedVec::ptr_eq(&old_s.cues, &new_s.cues) {
            let mut cues_diff = ListDiff::default();
            let keep: HashSet<CueId> = new_s.cues.iter().map(|c| c.id).collect();
            let mut cues_before = Vec::new();
            for (i, c) in old_s.cues.iter().enumerate() {
                if keep.contains(&c.id) {
                    cues_before.push(c.id);
                } else {
                    d.cues_removed.push((new_s.id, c.id));
                    cues_diff.removed.push((c.id, i));
                }
            }
            let old_map: HashMap<CueId, (usize, &Cue)> = old_s
                .cues
                .iter()
                .enumerate()
                .map(|(i, c)| (c.id, (i, c)))
                .collect();
            let mut cues_after = Vec::new();
            for (c_ord, new_c) in new_s.cues.iter().enumerate() {
                match old_map.get(&new_c.id).copied() {
                    None => {
                        d.cues_added.push((new_s.id, new_c.id, c_ord));
                        cues_diff.added.push((new_c.id, c_ord));
                    }
                    Some((old_c_ord, old_c)) => {
                        cues_after.push(new_c.id);
                        if old_c == new_c {
                            if old_c_ord != c_ord {
                                d.cues_reordered.push((new_s.id, new_c.id, c_ord));
                            }
                        } else {
                            d.cues_modified.push((new_s.id, new_c.id, c_ord));
                            cues_diff.modified.push((new_c.id, old_c_ord, c_ord));
                        }
                    }
                }
            }
            cues_diff.order = (cues_before != cues_after).then_some((cues_before, cues_after));
            if !cues_diff.is_empty() {
                cues_touched = true;
                d.cues.push((new_s.id, cues_diff));
            }
        }
        if meta_changed || cues_touched {
            d.subtitles_diff.modified.push((new_s.id, old_ord, ord));
        }
    }
    d.subtitles_diff.order = (kept_before != kept_after).then_some((kept_before, kept_after));
    d.subtitles_changed = !d.subtitles_added.is_empty()
        || !d.subtitles_removed.is_empty()
        || !d.subtitles_meta_changed.is_empty()
        || !d.subtitles_reordered.is_empty()
        || !d.cues_added.is_empty()
        || !d.cues_modified.is_empty()
        || !d.cues_reordered.is_empty()
        || !d.cues_removed.is_empty();
}

fn kept_slice<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    std::ptr::eq(a, b) || a == b
}

fn timeline_own_same(
    before: &Project,
    after: &Project,
    timelines: &SheetListDiff<TimelineId>,
) -> bool {
    if !timelines.added.is_empty() || !timelines.removed.is_empty() {
        return false;
    }
    if timelines.modified.iter().any(|e| {
        e.sheet
            .as_ref()
            .is_some_and(|s| s.own_changed || s.fps_changed.is_some() || s.drop_frame_changed)
    }) {
        return false;
    }
    let own = |p: &Project| -> Vec<(TimelineId, Option<Canvas>, Rational, bool)> {
        p.timelines
            .iter()
            .map(|t| (t.id, t.own, t.sheet.fps, t.sheet.drop_frame))
            .collect()
    };
    !timelines.modified.iter().any(|e| e.ord_changed) || own(before) == own(after)
}

fn held_lengths_same(
    before: &Project,
    after: &Project,
    timelines: &SheetListDiff<TimelineId>,
    compounds: &SheetListDiff<TimelineId>,
) -> bool {
    if timelines.is_empty() && compounds.is_empty() {
        return true;
    }
    let lengths = |p: &Project| -> Vec<(TimelineId, Rational, i64, bool)> {
        let held: HashSet<TimelineId> = edited::tracks(p)
            .flat_map(|(_, t)| t.compounds_held())
            .collect();
        let c = p
            .compounds
            .iter()
            .map(|k| (k.id, k.sheet.fps, k.frames, k.multicam));
        let ends = nesting::lengths(p);
        let t = p
            .timelines
            .iter()
            .map(|t| (t.id, t.sheet.fps, ends[&t.id].0, false));
        c.chain(t).filter(|(id, ..)| held.contains(id)).collect()
    };
    lengths(before) == lengths(after)
}

fn closed_kept(
    before: &Project,
    after: &Project,
    sheet_id: &SheetId,
    timelines: &SheetListDiff<TimelineId>,
    compounds: &SheetListDiff<TimelineId>,
    draft: &Option<SheetDiff>,
) -> bool {
    if timelines.is_empty() && compounds.is_empty() && draft.is_none() {
        return true;
    }
    let open = sheet_id.of();
    let tl_bad = timelines.modified.iter().any(|e| {
        Some(Of::Timeline(e.id)) != open && e.sheet.as_ref().is_some_and(SheetDiff::closed_changed)
    });
    let cp_bad = compounds.modified.iter().any(|e| {
        Some(Of::Compound(e.id)) != open && e.sheet.as_ref().is_some_and(SheetDiff::closed_changed)
    });
    let draft_bad = open.is_some() && draft.as_ref().is_some_and(SheetDiff::closed_changed);
    if tl_bad || cp_bad || draft_bad {
        return false;
    }
    let was: HashMap<Option<Of>, Contents<'_>> =
        edited::contents(before).map(|(_, of, s)| (of, s)).collect();
    edited::contents(after)
        .filter(|(_, of, _)| *of != open)
        .all(|(_, of, s)| {
            was.get(&of).is_some_and(|w| {
                s.tracks.same(w.tracks)
                    && s.marks == w.marks
                    && kept_slice(s.markers, w.markers)
                    && kept_slice(s.subtitles, w.subtitles)
            })
        })
}

#[allow(clippy::too_many_arguments)]
fn build_changes(
    before: &Project,
    sheet_id: &SheetId,
    after: &Project,
    same: bool,
    media: &MediaDiff,
    groups_changed: bool,
    stills_changed: bool,
    color_groups_changed: bool,
) -> Changes {
    #[derive(PartialEq)]
    enum Named<'a> {
        Media(&'a Media),
        Marker(&'a vidcut_project::model::Marker),
        Cue(SubtitleTrackId, &'a Cue),
        Group(&'a vidcut_project::model::SyncGroup),
        Still(&'a vidcut_project::model::Still),
        Album(&'a vidcut_project::model::Album),
        ColorGroup(&'a vidcut_project::model::ColorGroup),
        Timeline(
            &'a str,
            &'a str,
            (Rational, bool, i64),
            Option<Canvas>,
            Option<&'a vidcut_project::model::Grade>,
            Option<&'a vidcut_project::model::OfflineRef>,
        ),
    }
    struct DiffSkip {
        sheet: bool,
        media: bool,
        groups: bool,
        stills: bool,
        color_groups: bool,
        timelines: bool,
        markers: bool,
        subs: HashSet<SubtitleTrackId>,
    }
    fn index<'a>(
        p: &'a Project,
        sheet_id: &SheetId,
        skip: &DiffSkip,
    ) -> HashMap<ChangedId, Named<'a>> {
        let mut m: HashMap<ChangedId, Named<'a>> = HashMap::new();
        if !skip.media {
            for media in &p.media {
                m.insert(ChangedId::Media(media.id), Named::Media(media));
            }
        }
        if !skip.groups {
            for g in &p.groups {
                m.insert(ChangedId::SyncGroup(g.id), Named::Group(g));
            }
        }
        if !skip.stills {
            for s in &p.stills {
                m.insert(ChangedId::Still(s.id), Named::Still(s));
            }
            for a in &p.albums {
                m.insert(ChangedId::Album(a.id), Named::Album(a));
            }
        }
        if !skip.color_groups {
            for g in &p.color_groups {
                m.insert(ChangedId::ColorGroup(g.id), Named::ColorGroup(g));
            }
        }
        if !skip.timelines {
            for t in &p.timelines {
                m.insert(
                    ChangedId::Timeline(t.id),
                    Named::Timeline(
                        &t.name,
                        &t.bin,
                        (t.sheet.fps, t.sheet.drop_frame, t.sheet.start_tc),
                        t.own,
                        t.grade.as_ref(),
                        t.offline_ref.as_ref(),
                    ),
                );
            }
        }
        if !skip.sheet {
            return m;
        }
        if !skip.markers {
            for k in p.markers(sheet_id) {
                m.insert(ChangedId::Marker(k.id), Named::Marker(k));
            }
        }
        for t in p.subtitles(sheet_id) {
            if skip.subs.contains(&t.id) {
                continue;
            }
            for c in &t.cues {
                m.insert(ChangedId::Cue(c.id), Named::Cue(t.id, c));
            }
        }
        m
    }
    let edited = match same {
        true => after.tracks(sheet_id).edited(before.tracks(sheet_id)),
        false => Vec::new(),
    };
    let mut skip_subs = HashSet::new();
    if same {
        if std::ptr::eq(before.subtitles(sheet_id), after.subtitles(sheet_id)) {
            skip_subs.extend(before.subtitles(sheet_id).iter().map(|t| t.id));
        } else {
            for bs in before.subtitles(sheet_id) {
                if after
                    .subtitles(sheet_id)
                    .iter()
                    .find(|as_| as_.id == bs.id)
                    .is_some_and(|as_| SharedVec::ptr_eq(&bs.cues, &as_.cues))
                {
                    skip_subs.insert(bs.id);
                }
            }
        }
    }
    let skip = DiffSkip {
        sheet: same,
        media: !media.changed,
        groups: !groups_changed,
        stills: !stills_changed,
        color_groups: !color_groups_changed,
        timelines: SharedVec::ptr_eq(&before.timelines, &after.timelines),
        markers: same && before.markers(sheet_id) == after.markers(sheet_id),
        subs: skip_subs,
    };
    let a = index(before, sheet_id, &skip);
    let b = index(after, sheet_id, &skip);
    let mut c = Changes::default();
    for e in edited {
        match (e.was, e.now) {
            (None, Some(now)) => c.created.push(ChangedId::Clip(now.clip.id)),
            (Some(was), None) => c.deleted.push(ChangedId::Clip(was.clip.id)),
            (_, now) => c.modified.extend(now.map(|x| ChangedId::Clip(x.clip.id))),
        }
    }
    for (id, v) in &b {
        match a.get(id) {
            None => c.created.push(*id),
            Some(old) if old != v => c.modified.push(*id),
            _ => {}
        }
    }
    for id in a.keys() {
        if !b.contains_key(id) {
            c.deleted.push(*id);
        }
    }
    c.created.sort_unstable();
    c.modified.sort_unstable();
    c.deleted.sort_unstable();
    c
}

fn build_places(
    before: &Project,
    sheet_id: &SheetId,
    after: &Project,
    same: bool,
) -> (Vec<ClipId>, Vec<Span>) {
    if !same {
        return (Vec::new(), Vec::new());
    }
    let mut clips = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut shifted = Vec::new();
    let tracks: Vec<TrackId> = after
        .tracks(sheet_id)
        .iter()
        .chain(before.tracks(sheet_id))
        .map(|t| t.id)
        .collect();
    let mut seen = HashSet::new();
    let edited = after.tracks(sheet_id).edited(before.tracks(sheet_id));
    for id in tracks {
        if !seen.insert(id) {
            continue;
        }
        let (ta, tb) = (
            before.tracks(sheet_id).by_id(id),
            after.tracks(sheet_id).by_id(id),
        );
        let on = |from: i64, to: i64| Span {
            track: Some(AnyTrackId::Track(id)),
            from,
            to,
        };
        let mut here: Vec<_> = edited
            .iter()
            .map(|e| {
                (
                    e.was.and_then(|x| clip_on(x, id)),
                    e.now.and_then(|x| clip_on(x, id)),
                )
            })
            .filter(|(was, now)| was.is_some() || now.is_some())
            .collect();
        here.sort_by_key(|(was, now)| match (was, now) {
            (Some(c), _) => (0, c.start),
            (None, n) => (1, n.map_or(0, |n| n.start)),
        });
        for (was, now) in here {
            match (was, now) {
                (Some(c), None) => spans.push(on(c.start, c.end())),
                (Some(c), Some(n)) if c.clip == n.clip => {
                    shifted.push((n.id, on(c.start, c.end())));
                    shifted.push((n.id, on(n.start, n.end())));
                }
                (Some(c), Some(n)) => {
                    clips.push(n.id);
                    spans.push(on(c.start.min(n.start), c.end().max(n.end())));
                }
                (None, Some(n)) => {
                    clips.push(n.id);
                    spans.push(on(n.start, n.end()));
                }
                (None, None) => {}
            }
        }
        let (xa, xb) = (transitions_on(ta), transitions_on(tb));
        if xa == xb {
            continue;
        }
        let around = |t: Option<vidcut_project::model::TrackView<'_>>, x: &Transition| {
            cut(t?, x).map(|at| on(at - x.before, at + x.after))
        };
        let old: HashMap<TransitionId, &Transition> = xa.iter().map(|x| (x.id, x)).collect();
        for x in xb {
            if old.get(&x.id) != Some(&x) {
                spans.extend(around(tb, x));
                if let Some(o) = old.get(&x.id) {
                    spans.extend(around(ta, o));
                }
            }
        }
        let left: HashSet<TransitionId> = xb.iter().map(|x| x.id).collect();
        for x in xa.iter().filter(|x| !left.contains(&x.id)) {
            spans.extend(around(ta, x));
        }
    }
    if spans.is_empty() && clips.is_empty() {
        let mut named = HashSet::new();
        for (id, span) in shifted {
            if named.insert(id) {
                clips.push(id);
            }
            spans.push(span);
        }
    }
    if before.markers(sheet_id) != after.markers(sheet_id) {
        let marked = |p: &Project| -> BTreeMap<MarkerId, (i64, i64)> {
            p.markers(sheet_id)
                .iter()
                .map(|k| (k.id, (k.at, k.at + k.duration.max(1))))
                .collect()
        };
        let (ka, kb) = (marked(before), marked(after));
        for (id, span) in ka.iter().chain(&kb) {
            if ka.get(id) != kb.get(id) {
                spans.push(Span {
                    track: None,
                    from: span.0,
                    to: span.1,
                });
            }
        }
    }
    if before.subtitles(sheet_id) != after.subtitles(sheet_id) {
        let (qa, qb) = (
            cues(before.contents(sheet_id)),
            cues(after.contents(sheet_id)),
        );
        let mut hits: Vec<(SubtitleTrackId, &Cue)> = Vec::new();
        for (id, &(track, c)) in &qa {
            match qb.get(id) {
                Some(&now) if now == (track, c) => {}
                Some(&(t, n)) => {
                    hits.push((track, c));
                    hits.push((t, n));
                }
                None => hits.push((track, c)),
            }
        }
        for (id, &(track, c)) in &qb {
            if !qa.contains_key(id) {
                hits.push((track, c));
            }
        }
        let mut touched: BTreeMap<SubtitleTrackId, (i64, i64)> = BTreeMap::new();
        for (track, c) in hits {
            let e = touched.entry(track).or_insert((c.start, c.end()));
            *e = (e.0.min(c.start), e.1.max(c.end()));
        }
        spans.extend(touched.into_iter().map(|(track, (from, to))| Span {
            track: Some(AnyTrackId::Subtitle(track)),
            from,
            to,
        }));
    }
    (clips, merged(spans))
}
