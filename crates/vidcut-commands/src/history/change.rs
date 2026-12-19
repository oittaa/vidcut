use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use serde::{Deserialize, Serialize};

use crate::project_diff::{ClipEdit, MediaDiff, ProjectDiff, SheetDiff, SheetEntryDiff};
use vidcut_project::model::{
    Album, AlbumId, Bus, BusOrTrack, Canvas, Clip, ClipFilter, ClipId, Clips, ColorGroup,
    ColorGroupId, Compound, Cue, CueId, Draft, Grade, KeptCompound, Marker, MarkerId, Marks, Media,
    MediaId, MediaPool, Memory, MulticamAudio, NextIds, OfflineRef, OpenCompound, Project,
    RenderJob, RenderJobId, RenderRange, Settings, SharedNode, Sheet, Speakers, Still, StillId,
    SubtitleTrack, SubtitleTrackId, Subtitles, SyncGroup, SyncGroupId, TapeMarks, Timed, Timeline,
    TimelineId, Track, TrackId, TrackView, Tracks, Transition, TransitionId, Vca,
};
use vidcut_project::shared::{Shared, SharedVec};
use vidcut_project::time::Rational;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Swap<T> {
    pub before: T,
    pub after: T,
}

impl<T> Swap<T> {
    pub fn pick(&self, forward: bool) -> &T {
        if forward { &self.after } else { &self.before }
    }

    fn between(before: &T, after: &T) -> Option<Self>
    where
        T: Clone + PartialEq,
    {
        (before != after).then(|| Self {
            before: before.clone(),
            after: after.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShiftRun<Id> {
    pub first: Id,
    pub last: Id,
    pub by: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(
    serialize = "Id: Serialize, Item: Serialize, Edit: Serialize",
    deserialize = "Id: Deserialize<'de>, Item: Deserialize<'de>, Edit: Deserialize<'de>"
))]
pub struct ListChange<Id, Item, Edit> {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<(usize, Item)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<(usize, Item)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<(Vec<Id>, Vec<Id>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<ShiftRun<Id>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<(Id, Edit)>,
}

impl<Id, Item, Edit> ListChange<Id, Item, Edit> {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty()
            && self.added.is_empty()
            && self.order.is_none()
            && self.runs.is_empty()
            && self.modified.is_empty()
    }
}

impl<Id, Item, Edit> Default for ListChange<Id, Item, Edit> {
    fn default() -> Self {
        Self {
            removed: Vec::new(),
            added: Vec::new(),
            order: None,
            runs: Vec::new(),
            modified: Vec::new(),
        }
    }
}

pub type TrackHead = Track<(), TrackId, BusOrTrack>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkerEdit {
    At(Swap<i64>),
    Full(Box<Swap<Marker>>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CueEdit {
    Start(Swap<i64>),
    Full(Box<Swap<Cue>>),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Swap<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Swap<Clip>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Swap<Option<Shared<vidcut_project::model::Picture>>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayersChange {
    pub before_len: usize,
    pub after_len: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<(usize, ListChange<ClipId, Timed, ClipChange>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<(usize, Vec<Timed>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<(usize, Vec<Timed>)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Swap<TrackHead>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<ListChange<ClipId, Timed, ClipChange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<LayersChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transitions: Option<ListChange<TransitionId, Transition, Swap<Transition>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TracksChange {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<(usize, Track)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<(usize, Track)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<(Vec<TrackId>, Vec<TrackId>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<(TrackId, TrackChange)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrackMeta {
    pub name: Option<String>,
    pub language: Option<String>,
    pub shown: bool,
    pub destination: bool,
    pub locked: bool,
    pub style: vidcut_project::model::SubtitleStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrackChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Swap<SubtitleTrackMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cues: Option<ListChange<CueId, Cue, CueEdit>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineMeta {
    pub name: String,
    pub bin: String,
    pub own: Option<Canvas>,
    pub render: RenderRange,
    pub clip_filter: ClipFilter,
    pub buses: Option<Vec<Bus>>,
    pub monitor: Option<BusOrTrack>,
    pub vcas: Vec<Vca>,
    pub automation: bool,
    pub nested_end: Option<i64>,
    pub offline_ref: Option<OfflineRef>,
    pub fps: Rational,
    pub drop_frame: bool,
    pub start_tc: i64,
    pub marks: Marks,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TimelineChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Swap<TimelineMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Swap<Option<Grade>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<TracksChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<ListChange<MarkerId, Marker, MarkerEdit>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<ListChange<SubtitleTrackId, SubtitleTrack, SubtitleTrackChange>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundMeta {
    pub name: String,
    pub bin: String,
    pub removed: bool,
    pub sequence_id: String,
    pub frames: i64,
    pub fps: Rational,
    pub drop_frame: bool,
    pub start_tc: i64,
    pub marks: Marks,
    pub kept_otio: Option<vidcut_project::model::Kept>,
    pub kept: Option<KeptCompound>,
    pub multicam: bool,
    pub multicam_audio: MulticamAudio,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CompoundChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Swap<CompoundMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<TracksChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<ListChange<MarkerId, Marker, MarkerEdit>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<TracksChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<Swap<Marks>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<ListChange<MarkerId, Marker, MarkerEdit>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<ListChange<SubtitleTrackId, SubtitleTrack, SubtitleTrackChange>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Swap<Settings>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<ListChange<MediaId, Media, Swap<Media>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compounds: Option<ListChange<TimelineId, Compound, CompoundChange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound_path: Option<Swap<Vec<OpenCompound>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tape_marks: Option<Swap<TapeMarks>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timelines: Option<ListChange<TimelineId, Timeline, TimelineChange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent: Option<Swap<Vec<TimelineId>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_id: Option<Swap<NextIds>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bins: Option<Swap<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<ListChange<SyncGroupId, SyncGroup, Swap<SyncGroup>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speakers: Option<Swap<Speakers>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<ListChange<RenderJobId, RenderJob, Swap<RenderJob>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stills: Option<ListChange<StillId, Still, Swap<Still>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_nodes: Option<ListChange<u64, SharedNode, Swap<SharedNode>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albums: Option<ListChange<AlbumId, Album, Swap<Album>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_groups: Option<ListChange<ColorGroupId, ColorGroup, Swap<ColorGroup>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memories: Option<ListChange<char, Memory, Swap<Memory>>>,
}

pub fn same_content(a: &Project, b: &Project) -> bool {
    let Project {
        rev: _,
        edited: _,
        settings,
        media,
        draft,
        compounds,
        compound_path,
        tape_marks,
        timelines,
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
    } = a;
    settings == &b.settings
        && media == &b.media
        && draft == &b.draft
        && compounds == &b.compounds
        && compound_path == &b.compound_path
        && tape_marks == &b.tape_marks
        && timelines == &b.timelines
        && recent == &b.recent
        && next_id == &b.next_id
        && bins == &b.bins
        && groups == &b.groups
        && speakers == &b.speakers
        && queue == &b.queue
        && stills == &b.stills
        && shared_nodes == &b.shared_nodes
        && albums == &b.albums
        && color_groups == &b.color_groups
        && memories == &b.memories
}

impl ProjectChange {
    pub fn is_empty(&self) -> bool {
        let Self {
            settings,
            media,
            draft,
            compounds,
            compound_path,
            tape_marks,
            timelines,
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
        } = self;
        settings.is_none()
            && media.is_none()
            && draft.is_none()
            && compounds.is_none()
            && compound_path.is_none()
            && tape_marks.is_none()
            && timelines.is_none()
            && recent.is_none()
            && next_id.is_none()
            && bins.is_none()
            && groups.is_none()
            && speakers.is_none()
            && queue.is_none()
            && stills.is_none()
            && shared_nodes.is_none()
            && albums.is_none()
            && color_groups.is_none()
            && memories.is_none()
    }

    pub fn from_diff(before: &Project, after: &Project, diff: &ProjectDiff) -> Option<Self> {
        let Project {
            rev: _,
            edited: _,
            settings: b_settings,
            media: b_media,
            draft: b_draft,
            compounds: b_compounds,
            compound_path: b_compound_path,
            tape_marks: b_tape_marks,
            timelines: b_timelines,
            recent: b_recent,
            next_id: b_next_id,
            bins: b_bins,
            groups: b_groups,
            speakers: b_speakers,
            queue: b_queue,
            stills: b_stills,
            shared_nodes: b_shared_nodes,
            albums: b_albums,
            color_groups: b_color_groups,
            memories: b_memories,
        } = before;
        let Project {
            rev: _,
            edited: _,
            settings: a_settings,
            media: a_media,
            draft: a_draft,
            compounds: a_compounds,
            compound_path: a_compound_path,
            tape_marks: a_tape_marks,
            timelines: a_timelines,
            recent: a_recent,
            next_id: a_next_id,
            bins: a_bins,
            groups: a_groups,
            speakers: a_speakers,
            queue: a_queue,
            stills: a_stills,
            shared_nodes: a_shared_nodes,
            albums: a_albums,
            color_groups: a_color_groups,
            memories: a_memories,
        } = after;
        let change = Self {
            settings: diff
                .settings_changed
                .then(|| Swap::between(b_settings, a_settings))
                .flatten(),
            media: diff
                .media
                .changed
                .then(|| diff_media(b_media, a_media, &diff.media))
                .flatten(),
            draft: diff
                .draft
                .as_ref()
                .and_then(|d| diff_draft(b_draft, a_draft, d)),
            compounds: (!diff.compounds.is_empty())
                .then(|| diff_compounds(b_compounds, a_compounds, &diff.compounds.modified))
                .flatten(),
            compound_path: diff
                .compound_path_changed
                .then(|| Swap::between(b_compound_path, a_compound_path))
                .flatten(),
            tape_marks: diff
                .tape_marks_changed
                .then(|| Swap::between(b_tape_marks, a_tape_marks))
                .flatten(),
            timelines: (!diff.timelines.is_empty())
                .then(|| diff_timelines(b_timelines, a_timelines, &diff.timelines.modified))
                .flatten(),
            recent: diff
                .recent_changed
                .then(|| Swap::between(b_recent, a_recent))
                .flatten(),
            next_id: diff
                .next_id_changed
                .then(|| Swap::between(b_next_id, a_next_id))
                .flatten(),
            bins: diff
                .bins_changed
                .then(|| Swap::between(b_bins, a_bins))
                .flatten(),
            groups: diff
                .groups_changed
                .then(|| diff_plain_list(b_groups, a_groups, |g| g.id))
                .flatten(),
            speakers: diff
                .speakers_changed
                .then(|| Swap::between(b_speakers, a_speakers))
                .flatten(),
            queue: diff
                .queue_changed
                .then(|| diff_plain_list(b_queue, a_queue, |j| j.id))
                .flatten(),
            stills: diff
                .stills_changed
                .then(|| diff_plain_list(b_stills, a_stills, |s| s.id))
                .flatten(),
            shared_nodes: diff
                .shared_nodes_changed
                .then(|| diff_plain_list(b_shared_nodes, a_shared_nodes, |n| n.number))
                .flatten(),
            albums: diff
                .albums_changed
                .then(|| diff_plain_list(b_albums, a_albums, |a| a.id))
                .flatten(),
            color_groups: diff
                .color_groups_changed
                .then(|| diff_plain_list(b_color_groups, a_color_groups, |g| g.id))
                .flatten(),
            memories: diff
                .memories_changed
                .then(|| diff_plain_list(b_memories, a_memories, |m| m.slot))
                .flatten(),
        };
        let out = (!change.is_empty()).then_some(change);
        #[cfg(debug_assertions)]
        if let Some(c) = &out {
            let mut check = after.clone();
            c.apply(&mut check, false)
                .expect("project change applies backward");
            assert!(
                same_content(&check, before),
                "project change backward round-trip mismatch"
            );
            c.apply(&mut check, true)
                .expect("project change applies forward");
            assert!(
                same_content(&check, after),
                "project change forward round-trip mismatch"
            );
        }
        out
    }

    pub fn apply(&self, p: &mut Project, forward: bool) -> Result<(), String> {
        let Project {
            rev: _,
            edited: _,
            settings,
            media,
            draft,
            compounds,
            compound_path,
            tape_marks,
            timelines,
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
        let Self {
            settings: d_settings,
            media: d_media,
            draft: d_draft,
            compounds: d_compounds,
            compound_path: d_compound_path,
            tape_marks: d_tape_marks,
            timelines: d_timelines,
            recent: d_recent,
            next_id: d_next_id,
            bins: d_bins,
            groups: d_groups,
            speakers: d_speakers,
            queue: d_queue,
            stills: d_stills,
            shared_nodes: d_shared_nodes,
            albums: d_albums,
            color_groups: d_color_groups,
            memories: d_memories,
        } = self;
        apply_swap_opt(settings, d_settings, forward);
        if let Some(c) = d_media {
            apply_media_change(media, c, forward)?;
        }
        if let Some(c) = d_draft {
            apply_draft_change(draft, c, forward)?;
        }
        if let Some(c) = d_compounds {
            apply_shared_vec_change(compounds, c, forward, |k| k.id, apply_compound_change)?;
        }
        apply_swap_opt(compound_path, d_compound_path, forward);
        apply_swap_opt(tape_marks, d_tape_marks, forward);
        if let Some(c) = d_timelines {
            apply_shared_vec_change(timelines, c, forward, |t| t.id, apply_timeline_change)?;
        }
        apply_swap_opt(recent, d_recent, forward);
        apply_swap_opt(next_id, d_next_id, forward);
        apply_swap_opt(bins, d_bins, forward);
        if let Some(c) = d_groups {
            apply_shared_vec_change(groups, c, forward, |g| g.id, apply_swap)?;
        }
        apply_swap_opt(speakers, d_speakers, forward);
        if let Some(c) = d_queue {
            apply_shared_vec_change(queue, c, forward, |j| j.id, apply_swap)?;
        }
        if let Some(c) = d_stills {
            apply_shared_vec_change(stills, c, forward, |s| s.id, apply_swap)?;
        }
        if let Some(c) = d_shared_nodes {
            apply_shared_vec_change(shared_nodes, c, forward, |n| n.number, apply_swap)?;
        }
        if let Some(c) = d_albums {
            apply_shared_vec_change(albums, c, forward, |a| a.id, apply_swap)?;
        }
        if let Some(c) = d_color_groups {
            apply_shared_vec_change(color_groups, c, forward, |g| g.id, apply_swap)?;
        }
        if let Some(c) = d_memories {
            apply_shared_vec_change(memories, c, forward, |m| m.slot, apply_swap)?;
        }
        Ok(())
    }
}

fn apply_swap_opt<T: Clone>(dst: &mut T, swap: &Option<Swap<T>>, forward: bool) {
    if let Some(s) = swap {
        *dst = s.pick(forward).clone();
    }
}

fn apply_swap<T: Clone>(dst: &mut T, swap: &Swap<T>, forward: bool) -> Result<(), String> {
    *dst = swap.pick(forward).clone();
    Ok(())
}

fn fold_runs<Id: Clone, Item, Edit>(
    mut change: ListChange<Id, Item, Edit>,
    entries: impl IntoIterator<Item = (usize, Id, Edit, Option<i64>)>,
) -> ListChange<Id, Item, Edit> {
    let mut run: Option<(ShiftRun<Id>, Edit, usize, usize)> = None;
    for (at, id, edit, shift) in entries {
        if let (Some(by), Some((r, _, n, last))) = (shift.filter(|&b| b != 0), run.as_mut())
            && *last + 1 == at
            && r.by == by
        {
            r.last = id;
            *n += 1;
            *last = at;
            continue;
        }
        close_run(&mut change, run.take());
        match shift.filter(|&b| b != 0) {
            Some(by) => {
                let first = ShiftRun {
                    first: id.clone(),
                    last: id,
                    by,
                };
                run = Some((first, edit, 1, at));
            }
            None => change.modified.push((id, edit)),
        }
    }
    close_run(&mut change, run);
    change
}

fn close_run<Id, Item, Edit>(
    change: &mut ListChange<Id, Item, Edit>,
    run: Option<(ShiftRun<Id>, Edit, usize, usize)>,
) {
    match run {
        Some((r, _, n, _)) if n > 1 => change.runs.push(r),
        Some((r, edit, ..)) => change.modified.push((r.first, edit)),
        None => {}
    }
}

fn diff_plain_list<Id, Item>(
    before: &[Item],
    after: &[Item],
    id_of: impl Fn(&Item) -> Id,
) -> Option<ListChange<Id, Item, Swap<Item>>>
where
    Id: Copy + Eq + Hash,
    Item: Clone + PartialEq,
{
    diff_list_with(before, after, id_of, |a, b| {
        (a != b).then(|| {
            (
                Swap {
                    before: a.clone(),
                    after: b.clone(),
                },
                None,
            )
        })
    })
}

fn diff_list_with<Id, Item, Edit>(
    before: &[Item],
    after: &[Item],
    id_of: impl Fn(&Item) -> Id,
    mut edit_of: impl FnMut(&Item, &Item) -> Option<(Edit, Option<i64>)>,
) -> Option<ListChange<Id, Item, Edit>>
where
    Id: Copy + Eq + Hash,
    Item: Clone,
{
    let b_ids: HashMap<Id, (usize, &Item)> = before
        .iter()
        .enumerate()
        .map(|(i, x)| (id_of(x), (i, x)))
        .collect();
    let a_ids: HashSet<Id> = after.iter().map(&id_of).collect();
    let mut removed = Vec::new();
    let mut kept_before = Vec::new();
    for (i, item) in before.iter().enumerate() {
        let id = id_of(item);
        if a_ids.contains(&id) {
            kept_before.push(id);
        } else {
            removed.push((i, item.clone()));
        }
    }
    let mut added = Vec::new();
    let mut kept_after = Vec::new();
    let mut entries = Vec::new();
    for (j, item) in after.iter().enumerate() {
        let id = id_of(item);
        match b_ids.get(&id) {
            None => added.push((j, item.clone())),
            Some((_, old_item)) => {
                let kept_idx = kept_after.len();
                kept_after.push(id);
                if let Some((edit, shift)) = edit_of(old_item, item) {
                    entries.push((kept_idx, id, edit, shift));
                }
            }
        }
    }
    let order = (kept_before != kept_after).then_some((kept_before, kept_after));
    let out = fold_runs(
        ListChange {
            removed,
            added,
            order,
            runs: Vec::new(),
            modified: Vec::new(),
        },
        entries,
    );
    (!out.is_empty()).then_some(out)
}

fn diff_media(
    before: &MediaPool,
    after: &MediaPool,
    diff: &MediaDiff,
) -> Option<ListChange<MediaId, Media, Swap<Media>>> {
    let mod_ids: HashSet<MediaId> = diff.modified.iter().map(|(id, _)| *id).collect();
    let b_list: Vec<Media> = before.to_vec();
    let a_list: Vec<Media> = after.to_vec();
    diff_list_with(
        &b_list,
        &a_list,
        |m| m.id,
        |old, new| {
            mod_ids.contains(&new.id).then(|| {
                (
                    Swap {
                        before: old.clone(),
                        after: new.clone(),
                    },
                    None,
                )
            })
        },
    )
}

fn diff_markers(
    before: &[Marker],
    after: &[Marker],
) -> Option<ListChange<MarkerId, Marker, MarkerEdit>> {
    diff_list_with(
        before,
        after,
        |m| m.id,
        |old, new| {
            if old == new {
                return None;
            }
            let same_rest = old.id == new.id
                && old.duration == new.duration
                && old.name == new.name
                && old.color == new.color
                && old.note == new.note
                && old.keywords == new.keywords;
            if same_rest && old.at != new.at {
                let by = new.at.checked_sub(old.at);
                Some((
                    MarkerEdit::At(Swap {
                        before: old.at,
                        after: new.at,
                    }),
                    by,
                ))
            } else {
                Some((
                    MarkerEdit::Full(Box::new(Swap {
                        before: old.clone(),
                        after: new.clone(),
                    })),
                    None,
                ))
            }
        },
    )
}

fn diff_cues(before: &[Cue], after: &[Cue]) -> Option<ListChange<CueId, Cue, CueEdit>> {
    diff_list_with(
        before,
        after,
        |c| c.id,
        |old, new| {
            if old == new {
                return None;
            }
            let same_rest = old.id == new.id
                && old.duration == new.duration
                && old.text == new.text
                && old.place == new.place
                && old.words == new.words
                && old.speaker == new.speaker
                && old.color == new.color
                && old.style == new.style
                && old.picture == new.picture;
            if same_rest && old.start != new.start {
                let by = new.start.checked_sub(old.start);
                Some((
                    CueEdit::Start(Swap {
                        before: old.start,
                        after: new.start,
                    }),
                    by,
                ))
            } else {
                Some((
                    CueEdit::Full(Box::new(Swap {
                        before: old.clone(),
                        after: new.clone(),
                    })),
                    None,
                ))
            }
        },
    )
}

fn subtitle_meta(s: &SubtitleTrack) -> SubtitleTrackMeta {
    SubtitleTrackMeta {
        name: s.name.clone(),
        language: s.language.clone(),
        shown: s.shown,
        destination: s.destination,
        locked: s.locked,
        style: s.style.clone(),
    }
}

fn diff_subtitles(
    before: &Subtitles,
    after: &Subtitles,
    sheet: &SheetDiff,
) -> Option<ListChange<SubtitleTrackId, SubtitleTrack, SubtitleTrackChange>> {
    let meta_changed: HashSet<SubtitleTrackId> = sheet
        .subtitles_meta_changed
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let cues_touched: HashSet<SubtitleTrackId> = sheet
        .cues_added
        .iter()
        .map(|(t, _, _)| *t)
        .chain(sheet.cues_modified.iter().map(|(t, _, _)| *t))
        .chain(sheet.cues_reordered.iter().map(|(t, _, _)| *t))
        .chain(sheet.cues_removed.iter().map(|(t, _)| *t))
        .collect();
    diff_list_with(
        before,
        after,
        |s| s.id,
        |old, new| {
            let meta = meta_changed
                .contains(&new.id)
                .then(|| Swap::between(&subtitle_meta(old), &subtitle_meta(new)))
                .flatten();
            let cues = (cues_touched.contains(&new.id) && !SharedVec::ptr_eq(&old.cues, &new.cues))
                .then(|| diff_cues(&old.cues, &new.cues))
                .flatten();
            if meta.is_none() && cues.is_none() {
                None
            } else {
                Some((SubtitleTrackChange { meta, cues }, None))
            }
        },
    )
}

fn timeline_meta_and_grade(t: &Timeline) -> (TimelineMeta, &Option<Grade>) {
    let Timeline {
        id: _,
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
                markers: _,
            },
        subtitles: _,
    } = t;
    (
        TimelineMeta {
            name: name.clone(),
            bin: bin.clone(),
            own: *own,
            render: *render,
            clip_filter: clip_filter.clone(),
            buses: buses.clone(),
            monitor: *monitor,
            vcas: vcas.clone(),
            automation: *automation,
            nested_end: *nested_end,
            offline_ref: offline_ref.clone(),
            fps: *fps,
            drop_frame: *drop_frame,
            start_tc: *start_tc,
            marks: marks.clone(),
        },
        grade,
    )
}

fn diff_timelines(
    before: &[Timeline],
    after: &[Timeline],
    modified: &[SheetEntryDiff<TimelineId>],
) -> Option<ListChange<TimelineId, Timeline, TimelineChange>> {
    let by_id: HashMap<TimelineId, &SheetEntryDiff<TimelineId>> =
        modified.iter().map(|e| (e.id, e)).collect();
    diff_list_with(
        before,
        after,
        |t| t.id,
        |old, new| {
            let entry = by_id.get(&new.id)?;
            let (meta, grade) = if entry.meta_changed {
                let (bm, bg) = timeline_meta_and_grade(old);
                let (am, ag) = timeline_meta_and_grade(new);
                (Swap::between(&bm, &am), Swap::between(bg, ag))
            } else {
                (None, None)
            };
            let (tracks, markers, subtitles) = match &entry.sheet {
                Some(s) => (
                    s.tracks_changed
                        .then(|| diff_tracks(&old.sheet.tracks, &new.sheet.tracks, s))
                        .flatten(),
                    s.markers_changed
                        .then(|| diff_markers(&old.sheet.markers, &new.sheet.markers))
                        .flatten(),
                    s.subtitles_changed
                        .then(|| diff_subtitles(&old.subtitles, &new.subtitles, s))
                        .flatten(),
                ),
                None => (None, None, None),
            };
            if meta.is_none()
                && grade.is_none()
                && tracks.is_none()
                && markers.is_none()
                && subtitles.is_none()
            {
                None
            } else {
                Some((
                    TimelineChange {
                        meta,
                        grade,
                        tracks,
                        markers,
                        subtitles,
                    },
                    None,
                ))
            }
        },
    )
}

fn compound_meta(k: &Compound) -> CompoundMeta {
    let Compound {
        id: _,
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
                markers: _,
            },
        kept_otio,
        kept,
        multicam,
        multicam_audio,
    } = k;
    CompoundMeta {
        name: name.clone(),
        bin: bin.clone(),
        removed: *removed,
        sequence_id: sequence_id.clone(),
        frames: *frames,
        fps: *fps,
        drop_frame: *drop_frame,
        start_tc: *start_tc,
        marks: marks.clone(),
        kept_otio: kept_otio.clone(),
        kept: kept.clone(),
        multicam: *multicam,
        multicam_audio: *multicam_audio,
    }
}

fn diff_compounds(
    before: &[Compound],
    after: &[Compound],
    modified: &[SheetEntryDiff<TimelineId>],
) -> Option<ListChange<TimelineId, Compound, CompoundChange>> {
    let by_id: HashMap<TimelineId, &SheetEntryDiff<TimelineId>> =
        modified.iter().map(|e| (e.id, e)).collect();
    diff_list_with(
        before,
        after,
        |k| k.id,
        |old, new| {
            let entry = by_id.get(&new.id)?;
            let meta = entry
                .meta_changed
                .then(|| Swap::between(&compound_meta(old), &compound_meta(new)))
                .flatten();
            let (tracks, markers) = match &entry.sheet {
                Some(s) => (
                    s.tracks_changed
                        .then(|| diff_tracks(&old.sheet.tracks, &new.sheet.tracks, s))
                        .flatten(),
                    s.markers_changed
                        .then(|| diff_markers(&old.sheet.markers, &new.sheet.markers))
                        .flatten(),
                ),
                None => (None, None),
            };
            if meta.is_none() && tracks.is_none() && markers.is_none() {
                None
            } else {
                Some((
                    CompoundChange {
                        meta,
                        tracks,
                        markers,
                    },
                    None,
                ))
            }
        },
    )
}

fn diff_draft(before: &Draft, after: &Draft, sheet: &SheetDiff) -> Option<DraftChange> {
    let tracks = sheet
        .tracks_changed
        .then(|| diff_tracks(&before.tracks, &after.tracks, sheet))
        .flatten();
    let marks = sheet
        .marks_changed
        .then(|| Swap::between(&before.marks, &after.marks))
        .flatten();
    let markers = sheet
        .markers_changed
        .then(|| diff_markers(&before.markers, &after.markers))
        .flatten();
    let subtitles = sheet
        .subtitles_changed
        .then(|| diff_subtitles(&before.subtitles, &after.subtitles, sheet))
        .flatten();
    if tracks.is_none() && marks.is_none() && markers.is_none() && subtitles.is_none() {
        None
    } else {
        Some(DraftChange {
            tracks,
            marks,
            markers,
            subtitles,
        })
    }
}

fn track_head(t: TrackView<'_>) -> TrackHead {
    let mut head = t.head.clone().with_rows((), Vec::new()).0;
    head.transitions.clear();
    head
}

fn clip_index(view: TrackView<'_>, layer: usize, id: ClipId) -> Option<usize> {
    if layer == 0 {
        view.index_of(id)
    } else {
        view.layer_of(id)
            .filter(|(k, _)| *k + 1 == layer)
            .map(|(_, at)| at)
    }
}

fn clip_change(
    before: Timed<&Clip>,
    after: Timed<&Clip>,
    same_clip: bool,
) -> Option<(ClipChange, Option<i64>)> {
    if same_clip {
        return (before.start != after.start).then(|| {
            (
                ClipChange {
                    start: Some(Swap {
                        before: before.start,
                        after: after.start,
                    }),
                    body: None,
                    picture: None,
                },
                after.start.checked_sub(before.start),
            )
        });
    }
    let start = Swap::between(&before.start, &after.start);
    let same_pic = match (&before.picture, &after.picture) {
        (None, None) => true,
        (Some(pa), Some(pb)) => Shared::ptr_eq(pa, pb) || pa == pb,
        _ => false,
    };
    let picture = (!same_pic).then(|| Swap {
        before: before.picture.clone(),
        after: after.picture.clone(),
    });
    let mut b_body = before.clip.clone();
    let mut a_body = after.clip.clone();
    b_body.picture = None;
    a_body.picture = None;
    let body = (b_body != a_body).then_some(Swap {
        before: b_body,
        after: a_body,
    });
    if start.is_none() && body.is_none() && picture.is_none() {
        return None;
    }
    let shift = match (&start, &body, &picture) {
        (Some(s), None, None) => s.after.checked_sub(s.before),
        _ => None,
    };
    Some((
        ClipChange {
            start,
            body,
            picture,
        },
        shift,
    ))
}

fn diff_row(
    track_id: TrackId,
    layer: usize,
    b_view: TrackView<'_>,
    a_view: TrackView<'_>,
    b_row: Clips<'_>,
    a_row: Clips<'_>,
    edits: &[ClipEdit],
) -> Option<ListChange<ClipId, Timed, ClipChange>> {
    let here = (track_id, layer);
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut kept = Vec::new();
    for e in edits {
        let was_here = e.was == Some(here);
        let now_here = e.now == Some(here);
        if was_here && !now_here {
            let i = clip_index(b_view, layer, e.id).expect("removed clip on row");
            removed.push((i, b_row.at(i).cloned()));
        } else if !was_here && now_here {
            let j = clip_index(a_view, layer, e.id).expect("added clip on row");
            added.push((j, a_row.at(j).cloned()));
        } else if was_here && now_here {
            let i = clip_index(b_view, layer, e.id).expect("kept clip on before row");
            let j = clip_index(a_view, layer, e.id).expect("kept clip on after row");
            kept.push((i, j, b_row.at(i), a_row.at(j), e.same_clip));
        }
    }
    removed.sort_unstable_by_key(|x| x.0);
    added.sort_unstable_by_key(|x| x.0);
    kept.sort_unstable_by_key(|x| x.1);
    let rank = |at: usize, other: &[(usize, Timed)]| at - other.partition_point(|x| x.0 < at);
    let swapped = kept
        .iter()
        .any(|x| rank(x.0, &removed) != rank(x.1, &added));
    let order = swapped.then(|| {
        let left = |row: Clips<'_>, gone: &[(usize, Timed)]| {
            let mut gone = gone.iter().map(|x| x.0).peekable();
            row.iter()
                .enumerate()
                .filter(|(i, _)| gone.next_if_eq(i).is_none())
                .map(|(_, c)| c.id)
                .collect()
        };
        (left(b_row, &removed), left(a_row, &added))
    });
    let entries: Vec<_> = kept
        .into_iter()
        .filter_map(|(_, j, b, a, same_clip)| {
            let (cc, shift) = clip_change(b, a, same_clip)?;
            Some((rank(j, &added), a.id, cc, shift))
        })
        .collect();
    let out = fold_runs(
        ListChange {
            removed,
            added,
            order,
            runs: Vec::new(),
            modified: Vec::new(),
        },
        entries,
    );
    (!out.is_empty()).then_some(out)
}

fn diff_tracks(before: &Tracks, after: &Tracks, sheet: &SheetDiff) -> Option<TracksChange> {
    if before.same(after) {
        return None;
    }
    let meta_changed: HashSet<TrackId> = sheet
        .tracks_meta_changed
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let layers_resized: HashSet<TrackId> = sheet.layers_resized.iter().copied().collect();
    let mut row_edits: HashMap<(TrackId, usize), Vec<ClipEdit>> = HashMap::new();
    for &e in &sheet.clip_edits {
        if let Some(spot) = e.was {
            row_edits.entry(spot).or_default().push(e);
        }
        if let Some(spot) = e.now
            && e.now != e.was
        {
            row_edits.entry(spot).or_default().push(e);
        }
    }
    let mut removed = Vec::new();
    let mut kept_before = Vec::new();
    for (i, bt) in before.iter().enumerate() {
        if after.index_of(bt.id).is_some() {
            kept_before.push(bt.id);
        } else {
            removed.push((i, bt.to_track()));
        }
    }
    let mut added = Vec::new();
    let mut kept_after = Vec::new();
    let mut modified = Vec::new();
    for (j, at) in after.iter().enumerate() {
        let Some(bi) = before.index_of(at.id) else {
            added.push((j, at.to_track()));
            continue;
        };
        kept_after.push(at.id);
        let bt = before.at(bi);
        let head = meta_changed
            .contains(&at.id)
            .then(|| Swap::between(&track_head(bt), &track_head(at)))
            .flatten();
        let transitions = (sheet.transitions_changed && bt.transitions != at.transitions)
            .then(|| {
                let b_tr = bt.transitions.to_vec();
                let a_tr = at.transitions.to_vec();
                diff_plain_list(&b_tr, &a_tr, |x| x.id)
            })
            .flatten();
        let clips = row_edits
            .get(&(at.id, 0))
            .and_then(|edits| diff_row(at.id, 0, bt, at, bt.clips, at.clips, edits));
        let b_len = bt.layers.len();
        let a_len = at.layers.len();
        let mut kept_layers = Vec::new();
        for k in 0..b_len.min(a_len) {
            if let Some(edits) = row_edits.get(&(at.id, k + 1))
                && let (Some(br), Some(ar)) = (bt.row(k + 1), at.row(k + 1))
                && let Some(lc) = diff_row(at.id, k + 1, bt, at, br, ar, edits)
            {
                kept_layers.push((k, lc));
            }
        }
        let mut added_layers = Vec::new();
        if a_len > b_len {
            for k in b_len..a_len {
                if let Some(ar) = at.row(k + 1)
                    && !ar.is_empty()
                {
                    added_layers.push((k, ar.to_vec()));
                }
            }
        }
        let mut removed_layers = Vec::new();
        if b_len > a_len {
            for k in a_len..b_len {
                if let Some(br) = bt.row(k + 1)
                    && !br.is_empty()
                {
                    removed_layers.push((k, br.to_vec()));
                }
            }
        }
        let layers = (b_len != a_len
            || layers_resized.contains(&at.id)
            || !kept_layers.is_empty()
            || !added_layers.is_empty()
            || !removed_layers.is_empty())
        .then_some(LayersChange {
            before_len: b_len,
            after_len: a_len,
            kept: kept_layers,
            added: added_layers,
            removed: removed_layers,
        });
        if head.is_some() || clips.is_some() || layers.is_some() || transitions.is_some() {
            modified.push((
                at.id,
                TrackChange {
                    head,
                    clips,
                    layers,
                    transitions,
                },
            ));
        }
    }
    let order = (kept_before != kept_after).then_some((kept_before, kept_after));
    let out = TracksChange {
        removed,
        added,
        order,
        modified,
    };
    (!out.removed.is_empty()
        || !out.added.is_empty()
        || out.order.is_some()
        || !out.modified.is_empty())
    .then_some(out)
}

fn arrangement<Id: Copy + Eq + Hash>(ids: &[Id], order: &[Id]) -> Vec<usize> {
    let at: HashMap<Id, usize> = ids.iter().copied().zip(0..).collect();
    let wanted: Vec<usize> = order.iter().filter_map(|id| at.get(id).copied()).collect();
    let mut slots = wanted.clone();
    slots.sort_unstable();
    let mut from: Vec<usize> = (0..ids.len()).collect();
    for (slot, i) in slots.into_iter().zip(wanted) {
        from[slot] = i;
    }
    from
}

fn arrange_vec<T>(list: &mut Vec<T>, from: &[usize]) {
    let mut items: Vec<Option<T>> = list.drain(..).map(Some).collect();
    list.extend(from.iter().filter_map(|&i| items[i].take()));
}

fn insert_sorted<T: Clone>(list: &mut Vec<T>, items: &[(usize, T)]) -> Result<(), String> {
    let mut sorted: Vec<(usize, T)> = items.to_vec();
    sorted.sort_by_key(|(at, _)| *at);
    for (at, item) in sorted {
        if at > list.len() {
            return Err(format!("insert index {at} past len {}", list.len()));
        }
        list.insert(at, item);
    }
    Ok(())
}

fn apply_runs<Id: Copy + Eq + Hash + std::fmt::Display>(
    ids: &[Id],
    runs: &[ShiftRun<Id>],
    forward: bool,
    mut shift: impl FnMut(usize, i64) -> Result<(), String>,
) -> Result<(), String> {
    if runs.is_empty() {
        return Ok(());
    }
    let at: HashMap<Id, usize> = ids.iter().copied().zip(0..).collect();
    for run in runs {
        let first = *at
            .get(&run.first)
            .ok_or_else(|| format!("no {}", run.first))?;
        let last = *at
            .get(&run.last)
            .ok_or_else(|| format!("no {}", run.last))?;
        if first > last {
            return Err(format!("{} comes after {}", run.first, run.last));
        }
        let by = if forward {
            Some(run.by)
        } else {
            run.by.checked_neg()
        }
        .ok_or_else(|| format!("a shift by {} can't be undone", run.by))?;
        for i in first..=last {
            shift(i, by)?;
        }
    }
    Ok(())
}

fn apply_vec_change<Id, Item, Edit>(
    list: &mut Vec<Item>,
    change: &ListChange<Id, Item, Edit>,
    forward: bool,
    id_of: impl Fn(&Item) -> Id,
    mut apply_edit: impl FnMut(&mut Item, &Edit, bool) -> Result<(), String>,
    mut shift_item: impl FnMut(&mut Item, i64) -> Result<(), String>,
) -> Result<(), String>
where
    Id: Copy + Eq + Hash + std::fmt::Display,
    Item: Clone,
{
    let (gone, come) = if forward {
        (&change.removed, &change.added)
    } else {
        (&change.added, &change.removed)
    };
    if !gone.is_empty() {
        let going: HashSet<Id> = gone.iter().map(|(_, x)| id_of(x)).collect();
        list.retain(|x| !going.contains(&id_of(x)));
    }
    if forward && let Some((_, after)) = &change.order {
        let ids: Vec<Id> = list.iter().map(&id_of).collect();
        arrange_vec(list, &arrangement(&ids, after));
    }
    let ids: Vec<Id> = list.iter().map(&id_of).collect();
    apply_runs(&ids, &change.runs, forward, |i, by| {
        shift_item(&mut list[i], by)
    })?;
    if !change.modified.is_empty() {
        let at: HashMap<Id, usize> = ids.iter().copied().zip(0..).collect();
        for (id, edit) in &change.modified {
            let i = *at.get(id).ok_or_else(|| format!("no {id}"))?;
            apply_edit(&mut list[i], edit, forward)?;
        }
    }
    if !forward && let Some((before, _)) = &change.order {
        let ids: Vec<Id> = list.iter().map(&id_of).collect();
        arrange_vec(list, &arrangement(&ids, before));
    }
    insert_sorted(list, come)
}

fn apply_shared_vec_change<Id, Item, Edit>(
    list: &mut SharedVec<Item>,
    change: &ListChange<Id, Item, Edit>,
    forward: bool,
    id_of: impl Fn(&Item) -> Id,
    apply_edit: impl FnMut(&mut Item, &Edit, bool) -> Result<(), String>,
) -> Result<(), String>
where
    Id: Copy + Eq + Hash + std::fmt::Display,
    Item: Clone,
{
    let mut vec = list.to_vec();
    apply_vec_change(&mut vec, change, forward, id_of, apply_edit, |_, _| Ok(()))?;
    *list = vec.into();
    Ok(())
}

fn apply_media_change(
    pool: &mut MediaPool,
    change: &ListChange<MediaId, Media, Swap<Media>>,
    forward: bool,
) -> Result<(), String> {
    let (gone, come) = if forward {
        (&change.removed, &change.added)
    } else {
        (&change.added, &change.removed)
    };
    if !gone.is_empty() {
        let going: HashSet<MediaId> = gone.iter().map(|(_, m)| m.id).collect();
        pool.retain(|m| !going.contains(&m.id));
    }
    if forward && let Some((_, after)) = &change.order {
        let ids: Vec<MediaId> = pool.iter().map(|m| m.id).collect();
        pool.arrange(&arrangement(&ids, after));
    }
    if !change.modified.is_empty() {
        let ids: Vec<MediaId> = pool.iter().map(|m| m.id).collect();
        let at: HashMap<MediaId, usize> = ids.into_iter().zip(0..).collect();
        for (id, swap) in &change.modified {
            let i = *at.get(id).ok_or_else(|| format!("no {id}"))?;
            *pool.at_mut(i) = swap.pick(forward).clone();
        }
    }
    if !forward && let Some((before, _)) = &change.order {
        let ids: Vec<MediaId> = pool.iter().map(|m| m.id).collect();
        pool.arrange(&arrangement(&ids, before));
    }
    let mut sorted: Vec<(usize, Media)> = come.clone();
    sorted.sort_by_key(|(at, _)| *at);
    pool.insert(sorted)
}

fn apply_marker_edit(m: &mut Marker, edit: &MarkerEdit, forward: bool) -> Result<(), String> {
    match edit {
        MarkerEdit::At(s) => m.at = *s.pick(forward),
        MarkerEdit::Full(s) => *m = s.pick(forward).clone(),
    }
    Ok(())
}

fn apply_markers_change(
    markers: &mut SharedVec<Marker>,
    change: &ListChange<MarkerId, Marker, MarkerEdit>,
    forward: bool,
) -> Result<(), String> {
    let mut vec = markers.to_vec();
    apply_vec_change(
        &mut vec,
        change,
        forward,
        |m| m.id,
        apply_marker_edit,
        |m, by| {
            m.at =
                m.at.checked_add(by)
                    .ok_or_else(|| format!("at of {} goes out of range", m.id))?;
            Ok(())
        },
    )?;
    *markers = vec.into();
    Ok(())
}

fn apply_cue_edit(c: &mut Cue, edit: &CueEdit, forward: bool) -> Result<(), String> {
    match edit {
        CueEdit::Start(s) => c.start = *s.pick(forward),
        CueEdit::Full(s) => *c = s.pick(forward).clone(),
    }
    Ok(())
}

fn apply_subtitle_track_change(
    s: &mut SubtitleTrack,
    change: &SubtitleTrackChange,
    forward: bool,
) -> Result<(), String> {
    if let Some(m) = &change.meta {
        let meta = m.pick(forward).clone();
        s.name = meta.name;
        s.language = meta.language;
        s.shown = meta.shown;
        s.destination = meta.destination;
        s.locked = meta.locked;
        s.style = meta.style;
    }
    if let Some(cues) = &change.cues {
        let mut vec = s.cues.to_vec();
        apply_vec_change(
            &mut vec,
            cues,
            forward,
            |c| c.id,
            apply_cue_edit,
            |c, by| {
                c.start = c
                    .start
                    .checked_add(by)
                    .ok_or_else(|| format!("start of {} goes out of range", c.id))?;
                Ok(())
            },
        )?;
        s.cues = vec.into();
    }
    Ok(())
}

fn apply_subtitles_change(
    subs: &mut Subtitles,
    change: &ListChange<SubtitleTrackId, SubtitleTrack, SubtitleTrackChange>,
    forward: bool,
) -> Result<(), String> {
    let (gone, come) = if forward {
        (&change.removed, &change.added)
    } else {
        (&change.added, &change.removed)
    };
    if !gone.is_empty() {
        let going: HashSet<SubtitleTrackId> = gone.iter().map(|(_, s)| s.id).collect();
        subs.retain(|s| !going.contains(&s.id));
    }
    if forward && let Some((_, after)) = &change.order {
        let ids: Vec<SubtitleTrackId> = subs.iter().map(|s| s.id).collect();
        subs.arrange(&arrangement(&ids, after));
    }
    if !change.modified.is_empty() {
        for (id, sc) in &change.modified {
            let at = subs.index_of(*id).ok_or_else(|| format!("no {id}"))?;
            apply_subtitle_track_change(&mut subs[at], sc, forward)?;
        }
    }
    if !forward && let Some((before, _)) = &change.order {
        let ids: Vec<SubtitleTrackId> = subs.iter().map(|s| s.id).collect();
        subs.arrange(&arrangement(&ids, before));
    }
    let mut sorted: Vec<(usize, SubtitleTrack)> = come.clone();
    sorted.sort_by_key(|(at, _)| *at);
    for (at, s) in sorted {
        if at > subs.len() {
            return Err(format!("insert index {at} past len {}", subs.len()));
        }
        subs.insert(at, s);
    }
    Ok(())
}

fn apply_timeline_change(
    t: &mut Timeline,
    change: &TimelineChange,
    forward: bool,
) -> Result<(), String> {
    if let Some(m) = &change.meta {
        let meta = m.pick(forward).clone();
        t.name = meta.name;
        t.bin = meta.bin;
        t.own = meta.own;
        t.render = meta.render;
        t.clip_filter = meta.clip_filter;
        t.buses = meta.buses;
        t.monitor = meta.monitor;
        t.vcas = meta.vcas;
        t.automation = meta.automation;
        t.nested_end = meta.nested_end;
        t.offline_ref = meta.offline_ref;
        t.sheet.fps = meta.fps;
        t.sheet.drop_frame = meta.drop_frame;
        t.sheet.start_tc = meta.start_tc;
        t.sheet.marks = meta.marks;
    }
    apply_swap_opt(&mut t.grade, &change.grade, forward);
    if let Some(tracks) = &change.tracks {
        tracks.apply(&mut t.sheet.tracks, forward)?;
    }
    if let Some(markers) = &change.markers {
        apply_markers_change(&mut t.sheet.markers, markers, forward)?;
    }
    if let Some(subtitles) = &change.subtitles {
        apply_subtitles_change(&mut t.subtitles, subtitles, forward)?;
    }
    Ok(())
}

fn apply_compound_change(
    k: &mut Compound,
    change: &CompoundChange,
    forward: bool,
) -> Result<(), String> {
    if let Some(m) = &change.meta {
        let meta = m.pick(forward).clone();
        k.name = meta.name;
        k.bin = meta.bin;
        k.removed = meta.removed;
        k.sequence_id = meta.sequence_id;
        k.frames = meta.frames;
        k.sheet.fps = meta.fps;
        k.sheet.drop_frame = meta.drop_frame;
        k.sheet.start_tc = meta.start_tc;
        k.sheet.marks = meta.marks;
        k.kept_otio = meta.kept_otio;
        k.kept = meta.kept;
        k.multicam = meta.multicam;
        k.multicam_audio = meta.multicam_audio;
    }
    if let Some(tracks) = &change.tracks {
        tracks.apply(&mut k.sheet.tracks, forward)?;
    }
    if let Some(markers) = &change.markers {
        apply_markers_change(&mut k.sheet.markers, markers, forward)?;
    }
    Ok(())
}

fn apply_draft_change(d: &mut Draft, change: &DraftChange, forward: bool) -> Result<(), String> {
    if let Some(tracks) = &change.tracks {
        tracks.apply(&mut d.tracks, forward)?;
    }
    apply_swap_opt(&mut d.marks, &change.marks, forward);
    if let Some(markers) = &change.markers {
        apply_markers_change(&mut d.markers, markers, forward)?;
    }
    if let Some(subtitles) = &change.subtitles {
        apply_subtitles_change(&mut d.subtitles, subtitles, forward)?;
    }
    Ok(())
}

fn remove_row_clips(
    tracks: &mut Tracks,
    ti: usize,
    layer: usize,
    lc: &ListChange<ClipId, Timed, ClipChange>,
    forward: bool,
) {
    let gone = if forward { &lc.removed } else { &lc.added };
    if !gone.is_empty() {
        let going: HashSet<ClipId> = gone.iter().map(|(_, c)| c.id).collect();
        tracks.row_mut(ti, layer).retain(|c| !going.contains(&c.id));
    }
}

fn apply_row_phase2(
    tracks: &mut Tracks,
    ti: usize,
    layer: usize,
    lc: &ListChange<ClipId, Timed, ClipChange>,
    forward: bool,
) -> Result<(), String> {
    let mut row = tracks.row_mut(ti, layer);
    if forward && let Some((_, after)) = &lc.order {
        let ids: Vec<ClipId> = row.view().iter().map(|c| c.id).collect();
        row.arrange(&arrangement(&ids, after));
    }
    let ids: Vec<ClipId> = row.view().iter().map(|c| c.id).collect();
    apply_runs(&ids, &lc.runs, forward, |i, by| {
        let mut c = row.edit(i);
        c.start = c
            .start
            .checked_add(by)
            .ok_or_else(|| format!("start of {} goes out of range", c.id))?;
        Ok(())
    })?;
    if !lc.modified.is_empty() {
        let at: HashMap<ClipId, usize> = ids.iter().copied().zip(0..).collect();
        for (id, cc) in &lc.modified {
            let i = *at.get(id).ok_or_else(|| format!("no {id}"))?;
            let mut c = row.edit(i);
            if let Some(s) = &cc.start {
                c.start = *s.pick(forward);
            }
            if let Some(b) = &cc.body {
                let pic = if cc.picture.is_none() {
                    c.picture.take()
                } else {
                    None
                };
                *c = b.pick(forward).clone();
                if cc.picture.is_none() {
                    c.picture = pic;
                }
            }
            if let Some(p) = &cc.picture {
                c.picture = p.pick(forward).clone();
            }
        }
    }
    if !forward && let Some((before, _)) = &lc.order {
        let ids: Vec<ClipId> = row.view().iter().map(|c| c.id).collect();
        row.arrange(&arrangement(&ids, before));
    }
    Ok(())
}

fn insert_row_clips(
    tracks: &mut Tracks,
    ti: usize,
    layer: usize,
    lc: &ListChange<ClipId, Timed, ClipChange>,
    forward: bool,
) -> Result<(), String> {
    let come = if forward { &lc.added } else { &lc.removed };
    if come.is_empty() {
        return Ok(());
    }
    let mut sorted: Vec<(usize, Timed)> = come.clone();
    sorted.sort_by_key(|(at, _)| *at);
    let mut row = tracks.row_mut(ti, layer);
    for (at, clip) in sorted {
        if at > row.view().len() {
            return Err(format!("insert index {at} past len {}", row.view().len()));
        }
        row.insert(at, clip);
    }
    Ok(())
}

impl TracksChange {
    pub fn apply(&self, tracks: &mut Tracks, forward: bool) -> Result<(), String> {
        let (gone_tracks, come_tracks) = if forward {
            (&self.removed, &self.added)
        } else {
            (&self.added, &self.removed)
        };
        if !gone_tracks.is_empty() {
            let going: HashSet<TrackId> = gone_tracks.iter().map(|(_, t)| t.id).collect();
            tracks.retain(|t| !going.contains(&t.id));
        }
        for (track_id, tc) in &self.modified {
            let ti = tracks
                .index_of(*track_id)
                .ok_or_else(|| format!("no track {track_id}"))?;
            if let Some(lc) = &tc.clips {
                remove_row_clips(tracks, ti, 0, lc, forward);
            }
            if let Some(layers) = &tc.layers {
                for (k, lc) in &layers.kept {
                    remove_row_clips(tracks, ti, k + 1, lc, forward);
                }
                let target_len = if forward {
                    layers.after_len
                } else {
                    layers.before_len
                };
                tracks.track_mut(ti).truncate_layers(target_len);
            }
        }
        if let Some((before_ids, after_ids)) = &self.order {
            let ids: Vec<TrackId> = tracks.iter().map(|t| t.id).collect();
            tracks.arrange(&arrangement(
                &ids,
                if forward { after_ids } else { before_ids },
            ));
        }
        for (track_id, tc) in &self.modified {
            let ti = tracks
                .index_of(*track_id)
                .ok_or_else(|| format!("no track {track_id}"))?;
            if let Some(head) = &tc.head {
                tracks.track_mut(ti).set_meta(head.pick(forward).clone());
            }
            if let Some(tr) = &tc.transitions {
                tracks.track_mut(ti).transitions.change(|list| {
                    apply_vec_change(list, tr, forward, |x| x.id, apply_swap, |_, _| Ok(()))
                })?;
            }
            if let Some(lc) = &tc.clips {
                apply_row_phase2(tracks, ti, 0, lc, forward)?;
            }
            if let Some(layers) = &tc.layers {
                for (k, lc) in &layers.kept {
                    apply_row_phase2(tracks, ti, k + 1, lc, forward)?;
                }
                let target_len = if forward {
                    layers.after_len
                } else {
                    layers.before_len
                };
                let mut t = tracks.track_mut(ti);
                while t.layers.len() < target_len {
                    let at = t.layers.len();
                    t.insert_layer(at, Vec::new());
                }
            }
        }
        if !come_tracks.is_empty() {
            let mut sorted: Vec<(usize, Track)> = come_tracks.clone();
            sorted.sort_by_key(|(at, _)| *at);
            for (at, track) in sorted {
                if at > tracks.len() {
                    return Err(format!("insert index {at} past len {}", tracks.len()));
                }
                tracks.insert(at, track);
            }
        }
        for (track_id, tc) in &self.modified {
            let ti = tracks
                .index_of(*track_id)
                .ok_or_else(|| format!("no track {track_id}"))?;
            if let Some(lc) = &tc.clips {
                insert_row_clips(tracks, ti, 0, lc, forward)?;
            }
            if let Some(layers) = &tc.layers {
                for (k, lc) in &layers.kept {
                    insert_row_clips(tracks, ti, k + 1, lc, forward)?;
                }
                let come_layers = if forward {
                    &layers.added
                } else {
                    &layers.removed
                };
                for (k, clips) in come_layers {
                    let mut row = tracks.row_mut(ti, k + 1);
                    for (i, clip) in clips.iter().enumerate() {
                        row.insert(i, clip.clone());
                    }
                }
            }
        }
        Ok(())
    }
}
