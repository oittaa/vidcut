use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use vidcut_commands::{Changes, EditCommand, Request, SubtitlesCommand};
use vidcut_project::change::{Change, EditPiece, ItemList};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{
    Album, Clip, ClipCache, ClipFlags, ClipLabels, ClipRetime, Clips, ColorGroup, Compound, Cue,
    Edited, Marker, Media, MediaPool, Picture, Project, RowMut, ShiftedRun, Spot, SubtitleTrack,
    SyncGroup, Timeline, TrackMut, TrackView, Tracks, TracksDiff, Transitions, empty_opt_str,
};
use vidcut_project::shared::{Shared, SharedVec};

use super::*;

pub fn moved_to(request: &Request, result: &Value, p: &Project) -> Option<i64> {
    let moves = match request {
        Request::Subtitles(SubtitlesCommand::SubtitlesImport { .. })
        | Request::Edit(
            EditCommand::EditDelete { .. }
            | EditCommand::EditDeleteRange { .. }
            | EditCommand::EditDeleteRanges { .. }
            | EditCommand::EditCut { .. }
            | EditCommand::EditCloseGap { .. }
            | EditCommand::EditDeleteGaps {}
            | EditCommand::EditTrimToPlayhead { .. },
        ) => result.get("playhead").is_some(),
        Request::Edit(
            EditCommand::EditAppend { .. }
            | EditCommand::EditPlaceOnTop { .. }
            | EditCommand::EditSmartInsert { .. }
            | EditCommand::EditInsert { .. }
            | EditCommand::EditFitToFill { .. }
            | EditCommand::EditOverwrite { .. }
            | EditCommand::EditRippleOverwrite { .. }
            | EditCommand::EditCloseUp { .. }
            | EditCommand::EditSourceOverwrite { .. }
            | EditCommand::EditPaste { .. },
        ) => true,
        _ => false,
    };
    if !moves {
        return None;
    }
    if let Some(at) = result["playhead"].as_i64() {
        return Some(at);
    }
    let placed: Vec<&str> = match &result["clips"] {
        Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
        _ => result["clip"].as_str().into_iter().collect(),
    };
    placed
        .into_iter()
        .filter_map(|id| p.any_clip(id))
        .map(vidcut_project::model::ClipRef::end)
        .max()
}

pub(super) fn what(p: &Project, path: &[String]) -> String {
    for part in path.iter().rev() {
        if let Some(c) = p.clip(part) {
            return p.clip_name(c).unwrap_or_else(|| part.clone());
        }
        if let Some(m) = p.media(part) {
            return m.name.clone();
        }
        if p.markers.iter().any(|k| &k.id == part) || p.track(part).is_some() {
            return part.clone();
        }
        if let Some(c) = p.cue(part) {
            return format!(
                "\"{}\"",
                vidcut_project::cue_text::plain(&c.text).replace('\n', " ")
            );
        }
        if let Some(t) = p.subtitle_track(part) {
            return t.display_name();
        }
    }
    path.last().cloned().unwrap_or_default()
}

pub(super) fn shift<T>(n: u32, from: &mut Vec<T>, to: &mut Vec<T>) {
    for _ in 0..n {
        let Some(e) = from.pop() else { return };
        to.push(e);
    }
}

pub(super) fn to_json(p: &Project) -> Value {
    serde_json::to_value(p).expect("a project is JSON")
}

pub(super) enum OpenSheetTracks {
    Timeline(String, Option<Change>),
    Compound(String, Option<Change>),
}

pub(super) fn changed(before: &mut Project, after: &mut Project) -> Option<Change> {
    changed_with(before, after, None)
}

pub(super) fn changed_with(
    before: &mut Project,
    after: &mut Project,
    open_tracks: Option<OpenSheetTracks>,
) -> Option<Change> {
    let change = project_change_with(before, after, open_tracks);
    debug_assert_eq!(change, Change::between(&to_json(before), &to_json(after)));
    change
}

#[cfg(test)]
pub(super) fn project_change(a: &mut Project, b: &mut Project) -> Option<Change> {
    project_change_with(a, b, None)
}

pub(super) fn project_change_with(
    a: &mut Project,
    b: &mut Project,
    mut open_tracks: Option<OpenSheetTracks>,
) -> Option<Change> {
    use std::mem::take;
    let media = (take(&mut a.media), take(&mut b.media));
    let (mut tl_a, mut k_a) = a.take_sheets();
    let (mut tl_b, mut k_b) = b.take_sheets();
    let mut stills = (take(&mut a.stills), take(&mut b.stills));
    let mut shared_nodes = (take(&mut a.shared_nodes), take(&mut b.shared_nodes));
    let mut memories = (take(&mut a.memories), take(&mut b.memories));
    let mut color_groups = (take(&mut a.color_groups), take(&mut b.color_groups));
    let mut groups = (take(&mut a.groups), take(&mut b.groups));
    let mut queue = (take(&mut a.queue), take(&mut b.queue));
    let rest = leaf(a, b);
    let mut tl_open = match &mut open_tracks {
        Some(OpenSheetTracks::Timeline(id, ch)) => Some((std::mem::take(id), ch.take())),
        _ => None,
    };
    let mut k_open = match &mut open_tracks {
        Some(OpenSheetTracks::Compound(id, ch)) => Some((std::mem::take(id), ch.take())),
        _ => None,
    };
    let lists = [
        ("media", media_change(&media.0, &media.1)),
        (
            "timelines",
            listed(&mut tl_a, &mut tl_b, |a, b| {
                Change::of_items(
                    a,
                    b,
                    |t| &t.id,
                    |x, y| {
                        let pre = tl_open
                            .as_mut()
                            .filter(|(id, _)| id == &x.id && id == &y.id)
                            .map(|(_, ch)| ch.take());
                        timeline_change_with(x, y, pre)
                    },
                )
            }),
        ),
        (
            "compounds",
            listed(&mut k_a, &mut k_b, |a, b| {
                Change::of_items(
                    a,
                    b,
                    |k| &k.id,
                    |x, y| {
                        let pre = k_open
                            .as_mut()
                            .filter(|(id, _)| id == &x.id && id == &y.id)
                            .map(|(_, ch)| ch.take());
                        compound_change_with(x, y, pre)
                    },
                )
            }),
        ),
        (
            "stills",
            listed_vec(&mut stills.0, &mut stills.1, |a, b| {
                Change::of_items(a, b, |s| &s.id, leaf)
            }),
        ),
        (
            "shared_nodes",
            listed_vec(&mut shared_nodes.0, &mut shared_nodes.1, leaf),
        ),
        (
            "memories",
            listed_vec(&mut memories.0, &mut memories.1, leaf),
        ),
        (
            "color_groups",
            listed_vec(&mut color_groups.0, &mut color_groups.1, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "groups",
            listed_vec(&mut groups.0, &mut groups.1, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "queue",
            listed_vec(&mut queue.0, &mut queue.1, |a, b| {
                Change::of_items(a, b, |j| &j.id, leaf)
            }),
        ),
    ];
    (a.media, b.media) = media;
    (a.stills, b.stills) = stills;
    (a.shared_nodes, b.shared_nodes) = shared_nodes;
    (a.memories, b.memories) = memories;
    (a.color_groups, b.color_groups) = color_groups;
    (a.groups, b.groups) = groups;
    (a.queue, b.queue) = queue;
    a.put_sheets(tl_a, k_a);
    b.put_sheets(tl_b, k_b);
    joined(rest, lists)
}

pub(super) fn diff_vec<T: serde::Serialize + Clone + PartialEq>(
    a: &mut SharedVec<T>,
    b: &mut SharedVec<T>,
    items: impl FnOnce(&mut [T], &mut [T]) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    items(a, b)
}

pub(super) fn listed<T: serde::Serialize + Clone + PartialEq>(
    a: &mut SharedVec<T>,
    b: &mut SharedVec<T>,
    items: impl FnOnce(&mut SharedVec<T>, &mut SharedVec<T>) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(&**a)),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(&**b)),
        }),
        (false, false) => items(a, b),
    }
}

pub(super) fn listed_vec<T: serde::Serialize + PartialEq>(
    a: &mut Vec<T>,
    b: &mut Vec<T>,
    items: impl FnOnce(&mut Vec<T>, &mut Vec<T>) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(&*a)),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(&*b)),
        }),
        (false, false) => items(a, b),
    }
}

pub(super) fn tracks_markers_change(
    tracks: (&mut Tracks, &mut Tracks),
    markers: (&mut SharedVec<Marker>, &mut SharedVec<Marker>),
    subtitles: Option<(&mut SharedVec<SubtitleTrack>, &mut SharedVec<SubtitleTrack>)>,
    rest: Option<Change>,
    skip_empty_tracks: bool,
    precomputed_tracks: Option<Option<Change>>,
) -> Option<Change> {
    let tracks_change = match precomputed_tracks {
        Some(ch) => ch,
        None => tracks_change(tracks.0, tracks.1, skip_empty_tracks),
    };
    let markers_change = listed_vec(markers.0, markers.1, |a, b| {
        Change::of_items(
            a,
            b,
            |k| &k.id,
            |a, b| moved_only(a, b, |k| &mut k.at, "at"),
        )
    });
    let subtitles_change = subtitles.and_then(|(a, b)| {
        listed(a, b, |a, b| {
            Change::of_items(a, b, |s| &s.id, subtitle_track_change)
        })
    });
    let lists = [
        ("tracks", tracks_change),
        ("markers", markers_change),
        ("subtitles", subtitles_change),
    ];
    joined(rest, lists)
}

pub(super) fn timeline_change_with(
    a: &mut Timeline,
    b: &mut Timeline,
    precomputed_tracks: Option<Option<Change>>,
) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers, mut subtitles) = (
        (take(&mut a.tracks), take(&mut b.tracks)),
        (take(&mut a.markers), take(&mut b.markers)),
        (take(&mut a.subtitles), take(&mut b.subtitles)),
    );
    let rest = leaf(a, b);
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        Some((&mut subtitles.0, &mut subtitles.1)),
        rest,
        false,
        precomputed_tracks,
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
    (a.subtitles, b.subtitles) = subtitles;
    out
}

pub(super) fn compound_change_with(
    a: &mut Compound,
    b: &mut Compound,
    precomputed_tracks: Option<Option<Change>>,
) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers) = (
        (take(&mut a.tracks), take(&mut b.tracks)),
        (take(&mut a.markers), take(&mut b.markers)),
    );
    let rest = leaf(a, b);
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        None,
        rest,
        true,
        precomputed_tracks,
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
    out
}

fn tracks_change(a: &Tracks, b: &Tracks, skip_empty: bool) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    let diff = b.diff(a);
    tracks_change_from_diff(a, b, skip_empty, &diff)
}

pub(super) fn tracks_change_from_diff(
    a: &Tracks,
    b: &Tracks,
    skip_empty: bool,
    diff: &TracksDiff<'_>,
) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    if skip_empty && (a.is_empty() || b.is_empty()) {
        let all = |t: &Tracks| (!t.is_empty()).then(|| to_value(t));
        let (before, after) = (all(a), all(b));
        return (before != after).then_some(Change::Set { before, after });
    }
    let ids = |t: &Tracks| t.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let (ia, ib) = (ids(a), ids(b));
    let mut on: HashMap<&str, Vec<Edited<'_>>> = HashMap::new();
    for &e in &diff.clips {
        let (was, now) = (e.was.map(|x| x.track), e.now.map(|x| x.track));
        for track in was.into_iter().chain(now.filter(|_| was != now)) {
            on.entry(track).or_default().push(e);
        }
    }
    let mut shifted_on: HashMap<&str, Vec<ShiftedRun<'_>>> = HashMap::new();
    for &r in &diff.shifted {
        shifted_on.entry(r.track).or_default().push(r);
    }
    let on = |track: &str| on.get(track).map_or(&[][..], Vec::as_slice);
    let shifted = |track: &str| shifted_on.get(track).map_or(&[][..], Vec::as_slice);
    Change::of_lists(
        &ia.iter().map(String::as_str).collect::<Vec<_>>(),
        &ib.iter().map(String::as_str).collect::<Vec<_>>(),
        |i| to_value(&a.at(i).to_track()),
        |i| to_value(&b.at(i).to_track()),
        |i, j| {
            let id = &b.at(j).id;
            track_change(a.at(i), b.at(j), on(id), shifted(id))
        },
    )
}

pub(super) fn track_change(
    a: TrackView<'_>,
    b: TrackView<'_>,
    edited: &[Edited<'_>],
    shifted: &[ShiftedRun<'_>],
) -> Option<Change> {
    let over = |x: Option<Spot<'_>>| x.is_some_and(|x| x.layer > 0 && x.track == b.id);
    let layered = a.layers.len() != b.layers.len()
        || edited.iter().any(|e| over(e.was) || over(e.now))
        || shifted.iter().any(|r| r.layer > 0);
    let rest = |t: TrackView<'_>| {
        let mut head = match layered {
            true => t.without_clips(),
            false => t.bare(),
        };
        head.transitions.clear();
        head
    };
    let (mut ha, mut hb) = (rest(a), rest(b));
    let transitions_change = transitions_change(&a.head.transitions, &b.head.transitions);
    let lists = [
        (
            "clips",
            clips_change(&b.id, a.clips, b.clips, edited, shifted),
        ),
        ("transitions", transitions_change),
    ];
    joined(leaf(&mut ha, &mut hb), lists)
}

fn transitions_change(a: &Transitions, b: &Transitions) -> Option<Change> {
    if a.same(b) || a == b {
        return None;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(a)),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(b)),
        }),
        (false, false) => {
            if !a.has_duplicate_ids() && !b.has_duplicate_ids() {
                let mut added = Vec::new();
                let mut removed = Vec::new();
                let mut changed: Vec<(usize, String, Change)> = Vec::new();
                let mut fallback = false;
                b.diff(a, |idx, old, new| {
                    if fallback {
                        return;
                    }
                    match (old, new) {
                        (Some(w), Some(n)) if w.id == n.id => {
                            if let Some(ch) = leaf(&mut w.clone(), &mut n.clone()) {
                                changed.push((idx, n.id.clone(), ch));
                            }
                        }
                        (None, Some(n)) if idx >= a.len() && !a.has_id(&n.id) => {
                            added.push((idx, to_value(n)));
                        }
                        (Some(w), None) if idx >= b.len() && !b.has_id(&w.id) => {
                            removed.push((idx, to_value(w)));
                        }
                        _ => fallback = true,
                    }
                });
                if !fallback && (added.is_empty() || removed.is_empty()) {
                    let changed = changed
                        .iter()
                        .map(|(i, id, ch)| (*i, id.as_str(), ch.clone()))
                        .collect();
                    return Change::of_edits(removed, added, None, changed);
                }
            }
            let (mut va, mut vb) = (a.to_vec(), b.to_vec());
            Change::of_items(&mut va, &mut vb, |x| &x.id, leaf)
        }
    }
}

fn clips_change(
    track: &str,
    a: Clips<'_>,
    b: Clips<'_>,
    edited: &[Edited<'_>],
    shifted_runs: &[ShiftedRun<'_>],
) -> Option<Change> {
    let here = |x: &Spot<'_>| x.layer == 0 && x.track == track;
    let at = |row: Clips<'_>, s: Spot<'_>| {
        if s.track == track && s.layer == 0 {
            s.at
        } else {
            row.position_of(s.clip).expect("a clip of the row")
        }
    };
    let (mut removed, mut added, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    for &e in edited {
        match (e.was.filter(here), e.now.filter(here)) {
            (Some(x), Some(y)) => kept.push((at(a, x), at(b, y), x.clip, y.clip)),
            (Some(x), None) => removed.push((at(a, x), x.clip)),
            (None, Some(y)) => added.push((at(b, y), y.clip)),
            (None, None) => {}
        }
    }
    removed.sort_unstable_by_key(|x| x.0);
    added.sort_unstable_by_key(|x| x.0);
    kept.sort_unstable_by_key(|x| x.1);
    let rank = |at: usize, other: &[(usize, vidcut_project::model::ClipRef<'_>)]| {
        at - other.partition_point(|x| x.0 < at)
    };
    let mut swapped = (kept.iter()).any(|&(i, j, ..)| rank(i, &removed) != rank(j, &added));
    for r in shifted_runs.iter().filter(|r| r.layer == 0) {
        let rem_in = removed.partition_point(|x| x.0 < r.was_from + r.count)
            > removed.partition_point(|x| x.0 < r.was_from);
        let add_in = added.partition_point(|x| x.0 < r.now_from + r.count)
            > added.partition_point(|x| x.0 < r.now_from);
        if rem_in || add_in || rank(r.was_from, &removed) != rank(r.now_from, &added) {
            swapped = true;
            break;
        }
    }
    let order = swapped.then(|| {
        let left = |row: Clips<'_>, gone: &[(usize, vidcut_project::model::ClipRef<'_>)]| {
            let mut gone = gone.iter().map(|x| x.0).peekable();
            let clips = row.iter().enumerate();
            let clips = clips.filter(|(i, _)| gone.next_if_eq(i).is_none());
            clips.map(|(_, c)| c.id.clone()).collect()
        };
        (left(a, &removed), left(b, &added))
    });
    let json = |list: Vec<(usize, vidcut_project::model::ClipRef<'_>)>| -> Vec<(usize, Value)> {
        list.into_iter().map(|(at, c)| (at, to_value(&c))).collect()
    };
    if swapped {
        let mut changed: Vec<(usize, &str, Change)> = (kept.iter())
            .filter_map(|&(_, j, x, y)| {
                let change = clip_change(x, y)?;
                Some((rank(j, &added), y.id.as_str(), change))
            })
            .collect();
        let mut owned_ids: Vec<(usize, &str, Change)> = Vec::new();
        for r in shifted_runs.iter().filter(|r| r.layer == 0) {
            for (k, c) in r.iter().enumerate() {
                let j = r.now_from + k;
                owned_ids.push((
                    rank(j, &added),
                    c.id.as_str(),
                    shifted("start", c.start - r.delta, c.start),
                ));
            }
        }
        changed.extend(owned_ids);
        changed.sort_unstable_by_key(|x| x.0);
        return Change::of_edits(json(removed), json(added), order, changed);
    }
    let mut pieces: Vec<EditPiece<'_>> = (kept.iter())
        .filter_map(|&(_, j, x, y)| {
            let change = clip_change(x, y)?;
            Some(EditPiece::One(rank(j, &added), y.id.as_str(), change))
        })
        .collect();
    for r in shifted_runs.iter().filter(|r| r.layer == 0) {
        let at_rank = rank(r.now_from, &added);
        if r.count == 1 {
            let c = r.clips.at(r.now_from);
            pieces.push(EditPiece::One(
                at_rank,
                c.id.as_str(),
                shifted("start", c.start - r.delta, c.start),
            ));
        } else {
            pieces.push(EditPiece::Run {
                at: at_rank,
                count: r.count,
                first: r.clips.at(r.now_from).id.clone(),
                last: r.clips.at(r.now_from + r.count - 1).id.clone(),
                field: "start".to_string(),
                by: r.delta,
            });
        }
    }
    pieces.sort_unstable_by_key(|p| match p {
        EditPiece::One(at, ..) | EditPiece::Run { at, .. } => *at,
    });
    Change::of_edits_folded(json(removed), json(added), order, pieces)
}

fn media_change(a: &MediaPool, b: &MediaPool) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    let (a, b): (Vec<&Media>, Vec<&Media>) = (a.iter().collect(), b.iter().collect());
    changed_items(&a, &b, |m| &m.id, leaf)
}

fn changed_items<T: serde::Serialize + Clone + PartialEq>(
    a: &[&T],
    b: &[&T],
    id: impl Fn(&T) -> &str,
    each: impl Fn(&mut T, &mut T) -> Option<Change>,
) -> Option<Change> {
    Change::of_lists(
        &a.iter().map(|x| id(x)).collect::<Vec<_>>(),
        &b.iter().map(|x| id(x)).collect::<Vec<_>>(),
        |i| to_value(a[i]),
        |i| to_value(b[i]),
        |i, j| {
            let same = std::ptr::eq(a[i], b[j]) || a[i] == b[j];
            (!same).then(|| each(&mut a[i].clone(), &mut b[j].clone()))?
        },
    )
}

pub(super) fn subtitle_track_change(
    a: &mut SubtitleTrack,
    b: &mut SubtitleTrack,
) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let mut cues = (take(&mut a.cues), take(&mut b.cues));
    let rest = leaf(a, b);
    let lists = [(
        "cues",
        diff_vec(&mut cues.0, &mut cues.1, |a, b| {
            Change::of_items(
                a,
                b,
                |c| &c.id,
                |a, b| moved_only(a, b, |c| &mut c.start, "start"),
            )
        }),
    )];
    (a.cues, b.cues) = cues;
    joined(rest, lists)
}

pub type Chain = Vec<(usize, Vec<Entry>)>;

pub(crate) fn climb(
    chain: &[(usize, Vec<Entry>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
) -> Result<usize> {
    climb_with_pg(chain, project, last, moved, None)
}

pub(super) fn climb_with_pg(
    chain: &[(usize, Vec<Entry>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
    mut pg_ops: Option<&mut Vec<(vidcut_project::model::PowerGradesDelta, bool)>>,
) -> Result<usize> {
    let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
    let mut at = chain.first().map_or(0, |c| c.0);
    let mut placed: &[Entry] = &[];
    for (k, (inner, entries)) in chain.iter().enumerate() {
        if k > 0 {
            for e in placed[*inner..].iter().rev() {
                undo_step(project, &e.change, false).map_err(fits)?;
                if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                    dst.push(((**pg).clone(), false));
                }
            }
            if placed.len() > *inner {
                moved.push(Moved::Undo((placed.len() - inner) as u32));
            }
            at += inner;
        }
        let take = match k + 1 == chain.len() {
            true => last.min(entries.len()),
            false => entries.len(),
        };
        for e in &entries[..take] {
            undo_step(project, &e.change, true).map_err(fits)?;
            if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                dst.push(((**pg).clone(), true));
            }
        }
        moved.extend(
            entries[..take]
                .iter()
                .map(|e| Moved::Step(Arc::new(e.clone()))),
        );
        placed = &entries[..take];
    }
    Ok(at + placed.len())
}

pub(super) fn undo_step(
    p: &mut Project,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return apply_json(p, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["media", "timelines", "compounds"]);
    let (mut timelines, mut compounds) = p.take_sheets();
    let mut stepped = Ok(());
    if !rest.is_empty() {
        let kept_media = std::mem::take(&mut p.media);
        let kept_stills = (!rest.contains_key("stills")).then(|| std::mem::take(&mut p.stills));
        let kept_shared =
            (!rest.contains_key("shared_nodes")).then(|| std::mem::take(&mut p.shared_nodes));
        let kept_memories =
            (!rest.contains_key("memories")).then(|| std::mem::take(&mut p.memories));
        let kept_color_groups =
            (!rest.contains_key("color_groups")).then(|| std::mem::take(&mut p.color_groups));
        let kept_groups = (!rest.contains_key("groups")).then(|| std::mem::take(&mut p.groups));
        let kept_queue = (!rest.contains_key("queue")).then(|| std::mem::take(&mut p.queue));
        stepped = apply_json(p, &Change::Fields(rest), forward);
        p.media = kept_media;
        if let Some(v) = kept_stills {
            p.stills = v;
        }
        if let Some(v) = kept_shared {
            p.shared_nodes = v;
        }
        if let Some(v) = kept_memories {
            p.memories = v;
        }
        if let Some(v) = kept_color_groups {
            p.color_groups = v;
        }
        if let Some(v) = kept_groups {
            p.groups = v;
        }
        if let Some(v) = kept_queue {
            p.queue = v;
        }
    }
    for (name, c) in lists {
        if stepped.is_err() {
            break;
        }
        stepped = match name {
            "media" => c.apply_to_list(&mut MediaList(&mut p.media), forward),
            "timelines" => c.apply_to_items(
                &mut timelines,
                forward,
                |t| &t.id,
                timeline_step,
                shift_json,
            ),
            _ => c.apply_to_items(
                &mut compounds,
                forward,
                |k| &k.id,
                compound_step,
                shift_json,
            ),
        };
    }
    p.put_sheets(timelines, compounds);
    vidcut_project::nesting::synced(p);
    stepped
}

pub(super) fn tracks_markers_step(
    tracks: &mut Tracks,
    markers: &mut SharedVec<Marker>,
    mut subtitles: Option<&mut SharedVec<SubtitleTrack>>,
    lists: &[(&str, &Change)],
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::{apply_json, shift_json};
    for &(name, c) in lists {
        match name {
            "tracks" => c.apply_to_list(&mut TrackList(tracks), forward)?,
            "subtitles" => {
                if let Some(subs) = subtitles.as_deref_mut() {
                    c.apply_to_items(subs, forward, |s| &s.id, subtitle_track_step, shift_json)?;
                }
            }
            _ => c.apply_to_items(
                markers,
                forward,
                |k| &k.id,
                apply_json,
                |k, field, by| {
                    match field {
                        "at" => {
                            k.at =
                                k.at.checked_add(by)
                                    .ok_or(format!("at of {} goes out of range", k.id))?
                        }
                        _ => shift_json(k, field, by)?,
                    }
                    Ok(())
                },
            )?,
        }
    }
    Ok(())
}

pub(super) fn timeline_step(
    t: &mut Timeline,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::apply_json;
    let Change::Fields(fields) = change else {
        return apply_json(t, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["tracks", "markers", "subtitles"]);
    if !rest.is_empty() {
        use std::mem::take;
        let kept = (
            take(&mut t.tracks),
            take(&mut t.markers),
            take(&mut t.subtitles),
        );
        apply_json(t, &Change::Fields(rest), forward)?;
        (t.tracks, t.markers, t.subtitles) = kept;
    }
    tracks_markers_step(
        &mut t.tracks,
        &mut t.markers,
        Some(&mut t.subtitles),
        &lists,
        forward,
    )
}

pub(super) fn compound_step(
    k: &mut Compound,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::apply_json;
    let Change::Fields(fields) = change else {
        return apply_json(k, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["tracks", "markers"]);
    if !rest.is_empty() {
        use std::mem::take;
        let kept = (take(&mut k.tracks), take(&mut k.markers));
        apply_json(k, &Change::Fields(rest), forward)?;
        (k.tracks, k.markers) = kept;
    }
    tracks_markers_step(&mut k.tracks, &mut k.markers, None, &lists, forward)
}

pub(super) fn subtitle_track_step(
    s: &mut SubtitleTrack,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return apply_json(s, change, forward);
    };
    let (lists, rest) = split_fields(fields, &["cues"]);
    if !rest.is_empty() {
        let kept = std::mem::take(&mut s.cues);
        apply_json(s, &Change::Fields(rest), forward)?;
        s.cues = kept;
    }
    for (_, c) in lists {
        c.apply_to_items(
            &mut s.cues,
            forward,
            |c| &c.id,
            apply_json,
            |c, field, by| {
                match field {
                    "start" => {
                        c.start = c
                            .start
                            .checked_add(by)
                            .ok_or(format!("start of {} goes out of range", c.id))?
                    }
                    _ => shift_json(c, field, by)?,
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

fn read<T: serde::de::DeserializeOwned>(v: Value) -> std::result::Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

struct TrackList<'a>(&'a mut Tracks);

impl ItemList for TrackList<'_> {
    fn ids(&self) -> Vec<String> {
        self.0.iter().map(|t| t.id.clone()).collect()
    }

    fn set(&mut self, all: Value) -> std::result::Result<(), String> {
        *self.0 = read(all)?;
        Ok(())
    }

    fn change(
        &mut self,
        at: usize,
        change: &Change,
        forward: bool,
    ) -> std::result::Result<(), String> {
        track_step(self.0.track_mut(at), change, forward)
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> std::result::Result<(), String> {
        let mut head = self.0.at(at).bare();
        vidcut_project::change::shift_json(&mut head, field, by)?;
        self.0.track_mut(at).set_head(head);
        Ok(())
    }

    fn keep(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|t| keep(&t.id));
    }

    fn arrange(&mut self, from: &[usize]) {
        self.0.arrange(from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> std::result::Result<(), String> {
        for (at, item) in items {
            self.0.insert(at, read(item)?);
        }
        Ok(())
    }
}

struct MediaList<'a>(&'a mut MediaPool);

impl ItemList for MediaList<'_> {
    fn ids(&self) -> Vec<String> {
        self.0.iter().map(|m| m.id.clone()).collect()
    }

    fn set(&mut self, all: Value) -> std::result::Result<(), String> {
        *self.0 = read(all)?;
        Ok(())
    }

    fn change(
        &mut self,
        at: usize,
        change: &Change,
        forward: bool,
    ) -> std::result::Result<(), String> {
        vidcut_project::change::apply_json(self.0.at_mut(at), change, forward)
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> std::result::Result<(), String> {
        vidcut_project::change::shift_json(self.0.at_mut(at), field, by)
    }

    fn keep(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|m| keep(&m.id));
    }

    fn arrange(&mut self, from: &[usize]) {
        self.0.arrange(from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> std::result::Result<(), String> {
        let items = items.into_iter().map(|(at, m)| Ok((at, read(m)?)));
        self.0
            .insert(items.collect::<std::result::Result<_, String>>()?)
    }
}

struct ClipList<'a>(RowMut<'a>);

impl ItemList for ClipList<'_> {
    fn ids(&self) -> Vec<String> {
        self.0.view().iter().map(|c| c.id.clone()).collect()
    }

    fn has_index(&self) -> bool {
        true
    }

    fn len(&self) -> usize {
        self.0.view().len()
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.0.position_of_id(id)
    }

    fn set(&mut self, all: Value) -> std::result::Result<(), String> {
        self.0.replace(read::<Vec<Clip>>(all)?);
        Ok(())
    }

    fn change(
        &mut self,
        at: usize,
        change: &Change,
        forward: bool,
    ) -> std::result::Result<(), String> {
        apply_clip_change(&mut self.0, at, change, forward)
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> std::result::Result<(), String> {
        let mut c = self.0.edit(at);
        if field != "start" {
            return vidcut_project::change::shift_json(&mut *c, field, by);
        }
        let start = c.start.checked_add(by);
        c.start = start.ok_or(format!("start of {} goes out of range", c.id))?;
        Ok(())
    }

    fn shift_range(
        &mut self,
        range: std::ops::Range<usize>,
        field: &str,
        by: i64,
    ) -> std::result::Result<(), String> {
        if field == "start" {
            return self.0.shift_range_checked(range, by);
        }
        for at in range {
            self.shift(at, field, by)?;
        }
        Ok(())
    }

    fn keep(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|c| keep(c.id));
    }

    fn remove_ids(&mut self, gone: &HashSet<&str>) {
        self.0.take_ids(gone.iter().copied());
    }

    fn arrange(&mut self, from: &[usize]) {
        self.0.arrange(from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> std::result::Result<(), String> {
        for (at, item) in items {
            self.0.insert(at, read(item)?);
        }
        Ok(())
    }
}

pub(super) fn track_step(
    mut t: TrackMut<'_>,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    use std::mem::take;
    use vidcut_project::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return Err(format!("no change of track {}", t.id));
    };
    let (lists, rest) = split_fields(fields, &["clips", "transitions"]);
    if !rest.is_empty() {
        let layered = rest.contains_key("layers");
        let mut head = match layered {
            true => t.view().without_clips(),
            false => t.view().bare(),
        };
        let transitions = take(&mut head.transitions);
        apply_json(&mut head, &Change::Fields(rest), forward)?;
        head.transitions = transitions;
        if layered {
            let layers = take(&mut head.layers);
            t.set_layers(layers.into_iter().map(SharedVec::into_vec).collect());
        }
        t.set_head(head);
    }
    for (name, c) in lists {
        match name {
            "clips" => c.apply_to_list(&mut ClipList(t.clips()), forward)?,
            _ => t.transitions.change(|list| {
                c.apply_to_items(list, forward, |x| &x.id, apply_json, shift_json)
            })?,
        }
    }
    Ok(())
}

pub(super) fn split_fields<'a>(
    fields: &'a std::collections::BTreeMap<String, Change>,
    lists: &[&'a str],
) -> (
    Vec<(&'a str, &'a Change)>,
    std::collections::BTreeMap<String, Change>,
) {
    let mut named = Vec::new();
    let mut rest = std::collections::BTreeMap::new();
    for (k, c) in fields {
        match lists.iter().find(|l| **l == k.as_str()) {
            Some(l) => named.push((*l, c)),
            None => {
                rest.insert(k.clone(), c.clone());
            }
        }
    }
    (named, rest)
}

pub(super) fn clip_change<'a>(
    a: impl Into<vidcut_project::model::ClipRef<'a>>,
    b: impl Into<vidcut_project::model::ClipRef<'a>>,
) -> Option<Change> {
    let (a, b) = (a.into(), b.into());
    if a.same_but_start(b) {
        return (a.start != b.start).then(|| shifted("start", a.start, b.start));
    }
    let mut fields = BTreeMap::new();
    let req = |fields: &mut BTreeMap<String, Change>, key: &str, va: Value, vb: Value| {
        fields.insert(
            key.into(),
            Change::Set {
                before: Some(va),
                after: Some(vb),
            },
        );
    };
    let opt_str = |fields: &mut BTreeMap<String, Change>,
                   key: &str,
                   va: &Option<String>,
                   vb: &Option<String>| {
        if !(std::ptr::eq(va, vb) || va == vb) {
            fields.insert(
                key.into(),
                Change::Set {
                    before: va.as_ref().map(|s| Value::String(s.clone())),
                    after: vb.as_ref().map(|s| Value::String(s.clone())),
                },
            );
        }
    };
    let opt_scalar =
        |fields: &mut BTreeMap<String, Change>, key: &str, va: Option<Value>, vb: Option<Value>| {
            if va != vb {
                fields.insert(
                    key.into(),
                    Change::Set {
                        before: va,
                        after: vb,
                    },
                );
            }
        };
    let skip_bool = |fields: &mut BTreeMap<String, Change>, key: &str, va: bool, vb: bool| {
        if va != vb {
            fields.insert(
                key.into(),
                Change::Set {
                    before: va.then_some(Value::Bool(true)),
                    after: vb.then_some(Value::Bool(true)),
                },
            );
        }
    };
    fn opt_node<T: serde::Serialize + PartialEq>(
        fields: &mut BTreeMap<String, Change>,
        key: &str,
        va: &Option<T>,
        vb: &Option<T>,
    ) {
        if std::ptr::eq(va, vb) || va == vb {
            return;
        }
        let c = match (va, vb) {
            (Some(x), Some(y)) => Change::between(&to_value(x), &to_value(y)),
            (x, y) => Some(Change::Set {
                before: x.as_ref().map(to_value),
                after: y.as_ref().map(to_value),
            }),
        };
        if let Some(c) = c {
            fields.insert(key.into(), c);
        }
    }
    fn opt_vec<T: serde::Serialize + PartialEq>(
        fields: &mut BTreeMap<String, Change>,
        key: &str,
        va: &Vec<T>,
        vb: &Vec<T>,
    ) {
        if std::ptr::eq(va, vb) || va == vb {
            return;
        }
        let c = match (va.is_empty(), vb.is_empty()) {
            (true, true) => None,
            (false, true) => Some(Change::Set {
                before: Some(to_value(va)),
                after: None,
            }),
            (true, false) => Some(Change::Set {
                before: None,
                after: Some(to_value(vb)),
            }),
            (false, false) => Change::between(&to_value(va), &to_value(vb)),
        };
        if let Some(c) = c {
            fields.insert(key.into(), c);
        }
    }
    if a.start != b.start {
        req(&mut fields, "start", a.start.into(), b.start.into());
    }
    if !(std::ptr::eq(a.id, b.id) || a.id == b.id) {
        req(
            &mut fields,
            "id",
            Value::String(a.id.clone()),
            Value::String(b.id.clone()),
        );
    }
    if !(std::ptr::eq(a.media, b.media) || a.media == b.media) {
        req(
            &mut fields,
            "media",
            Value::String(a.media.clone()),
            Value::String(b.media.clone()),
        );
    }
    if a.duration != b.duration {
        req(
            &mut fields,
            "duration",
            a.duration.into(),
            b.duration.into(),
        );
    }
    if a.source_in != b.source_in {
        req(
            &mut fields,
            "source_in",
            a.source_in.into(),
            b.source_in.into(),
        );
    }
    if a.phase != b.phase {
        opt_scalar(
            &mut fields,
            "phase",
            (a.phase != 0.0).then(|| to_value(&a.phase)),
            (b.phase != 0.0).then(|| to_value(&b.phase)),
        );
    }
    if a.video != b.video {
        req(&mut fields, "video", a.video.into(), b.video.into());
    }
    skip_bool(&mut fields, "adjustment", a.adjustment, b.adjustment);
    opt_str(&mut fields, "compound", a.compound, b.compound);
    if a.link != b.link {
        opt_scalar(
            &mut fields,
            "link",
            a.link.map(Value::from),
            b.link.map(Value::from),
        );
    }
    if a.linked_at != b.linked_at {
        opt_scalar(
            &mut fields,
            "linked_at",
            a.linked_at.map(Value::from),
            b.linked_at.map(Value::from),
        );
    }
    if a.angle != b.angle {
        opt_scalar(
            &mut fields,
            "angle",
            a.angle.map(Value::from),
            b.angle.map(Value::from),
        );
    }
    if a.enabled != b.enabled {
        req(&mut fields, "enabled", a.enabled.into(), b.enabled.into());
    }
    skip_bool(&mut fields, "rendered", a.rendered, b.rendered);
    if a.retime != b.retime {
        opt_scalar(
            &mut fields,
            "retime",
            (!a.retime.is_project()).then(|| to_value(&a.retime)),
            (!b.retime.is_project()).then(|| to_value(&b.retime)),
        );
    }
    if a.render_cache != b.render_cache {
        opt_scalar(
            &mut fields,
            "render_cache",
            (!a.render_cache.is_auto()).then(|| to_value(&a.render_cache)),
            (!b.render_cache.is_auto()).then(|| to_value(&b.render_cache)),
        );
    }
    if a.grade_modified != b.grade_modified {
        opt_scalar(
            &mut fields,
            "grade_modified",
            a.grade_modified.map(Value::from),
            b.grade_modified.map(Value::from),
        );
    }
    opt_str(&mut fields, "name", a.name, b.name);
    opt_str(&mut fields, "color", a.color, b.color);
    opt_str(&mut fields, "color_group", a.color_group, b.color_group);
    opt_node(&mut fields, "picture", a.picture, b.picture);
    opt_node(&mut fields, "audio", a.audio, b.audio);
    opt_vec(
        &mut fields,
        "sound_channels",
        a.sound_channels,
        b.sound_channels,
    );
    opt_node(&mut fields, "effects", a.effects, b.effects);
    opt_node(&mut fields, "generator", a.generator, b.generator);
    opt_node(&mut fields, "title", a.title, b.title);
    opt_node(&mut fields, "speed", a.speed, b.speed);
    opt_node(&mut fields, "versions", a.versions, b.versions);
    opt_node(&mut fields, "takes", a.takes, b.takes);
    opt_node(&mut fields, "camera_raw", a.camera_raw, b.camera_raw);
    opt_vec(&mut fields, "markers", a.markers, b.markers);
    (!fields.is_empty()).then_some(Change::Fields(fields))
}

fn set_value(c: &Change, forward: bool) -> std::result::Result<Option<&Value>, String> {
    match c {
        Change::Set { before, after } => Ok(if forward {
            after.as_ref()
        } else {
            before.as_ref()
        }),
        _ => Err("expected scalar field change".into()),
    }
}

fn is_fast_clip_key(key: &str) -> bool {
    matches!(
        key,
        "start"
            | "enabled"
            | "rendered"
            | "retime"
            | "render_cache"
            | "grade_modified"
            | "name"
            | "color"
            | "color_group"
            | "picture"
    )
}

fn patch_flags(
    f: &mut ClipFlags,
    fields: &BTreeMap<String, Change>,
    forward: bool,
) -> std::result::Result<(), String> {
    if let Some(c) = fields.get("enabled") {
        let v = set_value(c, forward)?.ok_or("missing enabled")?;
        f.enabled = read::<bool>(v.clone())?;
    }
    if let Some(c) = fields.get("rendered") {
        f.rendered = match set_value(c, forward)? {
            Some(v) => read::<bool>(v.clone())?,
            None => false,
        };
    }
    if let Some(c) = fields.get("retime") {
        f.retime = match set_value(c, forward)? {
            Some(v) => read::<ClipRetime>(v.clone())?,
            None => ClipRetime::Project,
        };
    }
    if let Some(c) = fields.get("render_cache") {
        f.render_cache = match set_value(c, forward)? {
            Some(v) => read::<ClipCache>(v.clone())?,
            None => ClipCache::Auto,
        };
    }
    if let Some(c) = fields.get("grade_modified") {
        f.grade_modified = match set_value(c, forward)? {
            Some(Value::Null) | None => None,
            Some(v) => Some(read::<u64>(v.clone())?),
        };
    }
    Ok(())
}

fn patch_labels(
    l: &mut ClipLabels,
    fields: &BTreeMap<String, Change>,
    forward: bool,
) -> std::result::Result<(), String> {
    let opt = |key: &str| -> std::result::Result<Option<Shared<Option<String>>>, String> {
        let Some(c) = fields.get(key) else {
            return Ok(None);
        };
        Ok(Some(match set_value(c, forward)? {
            Some(Value::Null) | None => empty_opt_str(),
            Some(v) => Shared::new(Some(read::<String>(v.clone())?)),
        }))
    };
    if let Some(v) = opt("name")? {
        l.name = v;
    }
    if let Some(v) = opt("color")? {
        l.color = v;
    }
    if let Some(v) = opt("color_group")? {
        l.color_group = v;
    }
    Ok(())
}

fn apply_clip_change(
    row: &mut RowMut<'_>,
    at: usize,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    let Change::Fields(fields) = change else {
        return clip_step(&mut row.edit(at), change, forward);
    };
    if !fields.keys().all(|k| is_fast_clip_key(k)) {
        return clip_step(&mut row.edit(at), change, forward);
    }
    if let Some(c) = fields.get("start") {
        let val = set_value(c, forward)?.ok_or("missing start")?;
        row.set_start(at, read::<i64>(val.clone())?);
    }
    let has_flags = fields.keys().any(|k| {
        matches!(
            k.as_str(),
            "enabled" | "rendered" | "retime" | "render_cache" | "grade_modified"
        )
    });
    if has_flags {
        let mut res = Ok(());
        row.edit_flags(at, |f| res = patch_flags(f, fields, forward));
        res?;
    }
    let has_labels = fields
        .keys()
        .any(|k| matches!(k.as_str(), "name" | "color" | "color_group"));
    if has_labels {
        let mut res = Ok(());
        row.edit_labels(at, |l| res = patch_labels(l, fields, forward));
        res?;
    }
    if let Some(c) = fields.get("picture") {
        let mut res: std::result::Result<(), String> = Ok(());
        row.edit_picture(at, |pic| {
            res = match c {
                Change::Set { before, after } => {
                    let v = if forward { after } else { before };
                    match v {
                        None | Some(Value::Null) => {
                            *pic = None;
                            Ok(())
                        }
                        Some(v) => read::<Picture>(v.clone()).map(|p| {
                            *pic = Some(Shared::new(p));
                        }),
                    }
                }
                _ => vidcut_project::change::apply_json(pic, c, forward),
            };
        });
        res?;
    }
    Ok(())
}

fn shifted(field: &str, was: i64, is: i64) -> Change {
    let set = Change::Set {
        before: Some(was.into()),
        after: Some(is.into()),
    };
    Change::Fields([(field.to_string(), set)].into())
}

pub(super) fn clip_step(
    c: &mut Clip,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    if let Change::Fields(fields) = change
        && !fields.contains_key("picture")
    {
        let pic = c.picture.take();
        let out = vidcut_project::change::apply_json(c, change, forward);
        c.picture = pic;
        return out;
    }
    vidcut_project::change::apply_json(c, change, forward)
}

pub(super) fn moved_only<T: serde::Serialize + PartialEq>(
    a: &mut T,
    b: &mut T,
    at: impl Fn(&mut T) -> &mut i64,
    field: &str,
) -> Option<Change> {
    let (was, is) = (*at(a), *at(b));
    if was != is {
        *at(a) = is;
        let only = a == b;
        *at(a) = was;
        if only {
            return Some(shifted(field, was, is));
        }
    }
    leaf(a, b)
}

pub(super) fn leaf<T: serde::Serialize + PartialEq>(a: &mut T, b: &mut T) -> Option<Change> {
    if a == b {
        return None;
    }
    Change::between(&to_value(&*a), &to_value(&*b))
}

pub(super) fn joined<const N: usize>(
    rest: Option<Change>,
    lists: [(&str, Option<Change>); N],
) -> Option<Change> {
    let mut fields = match rest {
        Some(Change::Fields(fields)) => fields,
        None => Default::default(),
        Some(_) => unreachable!("an object's change is its fields'"),
    };
    for (name, change) in lists {
        if let Some(c) = change {
            fields.insert(name.to_string(), c);
        }
    }
    (!fields.is_empty()).then_some(Change::Fields(fields))
}

pub(super) fn to_value<T: serde::Serialize + ?Sized>(x: &T) -> Value {
    serde_json::to_value(x).expect("a project is JSON")
}

pub(super) fn label_of(request: &Request, project: &Project, playhead: Option<i64>) -> String {
    let json = serde_json::to_value(request).unwrap_or_default();
    let method = json["method"]
        .as_str()
        .map_or_else(|| request.method(), String::from);
    crate::describe::describe_at(&method, &json["params"], Some(project), playhead)
}

pub(super) fn label_of_call(
    call: &vidcut_commands::steps::Call,
    project: &Project,
    playhead: Option<i64>,
) -> String {
    crate::describe::describe_at(&call.method, &call.params, Some(project), playhead)
}

pub(super) fn diff(before: &Project, after: &Project) -> Changes {
    diff_with(before, after, None)
}

pub(super) fn diff_with(
    before: &Project,
    after: &Project,
    precomputed: Option<&TracksDiff<'_>>,
) -> Changes {
    #[derive(PartialEq)]
    enum Named<'a> {
        Media(&'a Media),
        Marker(&'a Marker),
        Cue(&'a str, &'a Cue),
        Group(&'a SyncGroup),
        Still(&'a vidcut_project::model::Still),
        Album(&'a Album),
        ColorGroup(&'a ColorGroup),
        Timeline(
            &'a str,
            &'a str,
            i64,
            Option<vidcut_project::model::TimelineSettings>,
            Option<&'a vidcut_project::model::Grade>,
            Option<&'a vidcut_project::model::OfflineRef>,
        ),
    }
    struct DiffSkip<'a> {
        sheet: bool,
        media: bool,
        groups: bool,
        stills: bool,
        color_groups: bool,
        timelines: bool,
        markers: bool,
        subs: HashSet<&'a str>,
    }
    fn index<'a>(p: &'a Project, skip: &DiffSkip<'_>) -> HashMap<&'a str, Named<'a>> {
        let mut m: HashMap<&'a str, Named<'a>> = HashMap::new();
        if !skip.media {
            for media in &p.media {
                m.insert(media.id.as_str(), Named::Media(media));
            }
        }
        if !skip.groups {
            for g in &p.groups {
                m.insert(g.id.as_str(), Named::Group(g));
            }
        }
        if !skip.stills {
            for s in &p.stills {
                m.insert(s.id.as_str(), Named::Still(s));
            }
            for a in &p.albums {
                m.insert(a.id.as_str(), Named::Album(a));
            }
        }
        if !skip.color_groups {
            for g in &p.color_groups {
                m.insert(g.id.as_str(), Named::ColorGroup(g));
            }
        }
        if !skip.timelines {
            for t in &p.timelines {
                m.insert(
                    t.id.as_str(),
                    Named::Timeline(
                        &t.name,
                        &t.bin,
                        t.start_tc,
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
            for k in &p.markers {
                m.insert(k.id.as_str(), Named::Marker(k));
            }
        }
        for t in &p.subtitles {
            if skip.subs.contains(t.id.as_str()) {
                continue;
            }
            for c in &t.cues {
                m.insert(c.id.as_str(), Named::Cue(&t.id, c));
            }
        }
        m
    }
    let same = before.sheet_key() == after.sheet_key();
    let owned_diff;
    let tracks_diff = match (same, precomputed) {
        (true, Some(d)) => Some(d),
        (true, None) => {
            owned_diff = after.tracks.diff(&before.tracks);
            Some(&owned_diff)
        }
        (false, _) => None,
    };
    let mut skip_subs = HashSet::new();
    if same {
        if SharedVec::ptr_eq(&before.subtitles, &after.subtitles) {
            for s in &before.subtitles {
                skip_subs.insert(s.id.as_str());
            }
        } else {
            for bs in &before.subtitles {
                if after
                    .subtitles
                    .iter()
                    .find(|as_| as_.id == bs.id)
                    .is_some_and(|as_| SharedVec::ptr_eq(&bs.cues, &as_.cues))
                {
                    skip_subs.insert(bs.id.as_str());
                }
            }
        }
    }
    let skip = DiffSkip {
        sheet: same,
        media: before.media.same(&after.media),
        groups: before.groups == after.groups,
        stills: before.stills == after.stills && before.albums == after.albums,
        color_groups: before.color_groups == after.color_groups,
        timelines: SharedVec::ptr_eq(&before.timelines, &after.timelines),
        markers: before.markers == after.markers,
        subs: skip_subs,
    };
    let a = index(before, &skip);
    let b = index(after, &skip);
    let mut created = Vec::new();
    let mut modified = Vec::new();
    let mut deleted = Vec::new();
    for (id, v) in &b {
        match a.get(id) {
            None => created.push(id.to_string()),
            Some(old) if old != v => modified.push(id.to_string()),
            _ => {}
        }
    }
    for id in a.keys() {
        if !b.contains_key(id) {
            deleted.push(id.to_string());
        }
    }
    if let Some(td) = tracks_diff {
        for e in &td.clips {
            match (e.was, e.now) {
                (Some(w), Some(n)) => {
                    let id = n.clip.id.as_str();
                    if !a.contains_key(id)
                        && !b.contains_key(id)
                        && (w.track, w.layer, w.clip) != (n.track, n.layer, n.clip)
                    {
                        modified.push(n.clip.id.clone());
                    }
                }
                (None, Some(n)) => {
                    let id = n.clip.id.as_str();
                    if !a.contains_key(id) && !b.contains_key(id) {
                        created.push(n.clip.id.clone());
                    }
                }
                (Some(w), None) => {
                    let id = w.clip.id.as_str();
                    if !a.contains_key(id) && !b.contains_key(id) {
                        deleted.push(w.clip.id.clone());
                    }
                }
                (None, None) => {}
            }
        }
        for run in &td.shifted {
            for clip in run.iter() {
                let id = clip.id.as_str();
                if !a.contains_key(id) && !b.contains_key(id) {
                    modified.push(clip.id.clone());
                }
            }
        }
    }
    let key = |s: &String| (s.chars().next(), s[1..].parse::<u64>().unwrap_or(0));
    if created.len() > 1 {
        created.sort_by_cached_key(key);
    }
    if modified.len() > 1 {
        modified.sort_by_cached_key(key);
    }
    if deleted.len() > 1 {
        deleted.sort_by_cached_key(key);
    }
    Changes {
        created: SharedVec::from_vec(created),
        modified: SharedVec::from_vec(modified),
        deleted: SharedVec::from_vec(deleted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Settings, Track, TrackKind, block_clip};

    #[test]
    fn columnar_clip_change_and_apply_round_trip() {
        let mut before = Project::new(Settings::default());
        before.tracks = Tracks::from(vec![Track {
            clips: vec![block_clip("c1".into(), (10, 50), None, None, true)].into(),
            ..Track::new("V1", TrackKind::Video)
        }]);
        let no = before.tracks.low_no("c1").unwrap();

        let mut after = before.clone();
        after.tracks.edit_flags(no, |f| {
            f.enabled = false;
            f.rendered = true;
            f.retime = ClipRetime::FrameBlend;
        });
        after.tracks.edit_labels(no, |l| {
            l.color = Shared::new(Some("teal".into()));
            l.name = Shared::new(Some("Title".into()));
        });
        after.tracks.edit_picture(no, |p| {
            *p = Some(Shared::new(Picture {
                zoom: Some([1.5, 1.5]),
                ..Picture::default()
            }));
        });
        after.tracks.clips_mut(0).set_start(0, 25);

        let c = clip_change(
            before.tracks.clip("c1").unwrap(),
            after.tracks.clip("c1").unwrap(),
        )
        .unwrap();
        let ref_c = Change::between(
            &to_value(&before.tracks.clip("c1").unwrap()),
            &to_value(&after.tracks.clip("c1").unwrap()),
        )
        .unwrap();
        assert_eq!(c, ref_c);

        let mut redo = before.clone();
        apply_clip_change(&mut redo.tracks.clips_mut(0), 0, &c, true).unwrap();
        assert_eq!(redo.tracks, after.tracks);
        apply_clip_change(&mut redo.tracks.clips_mut(0), 0, &c, false).unwrap();
        assert_eq!(redo.tracks, before.tracks);
    }

    #[test]
    fn transitions_change_matches_json_across_shapes() {
        use vidcut_project::model::{Kept, Transition};
        let tr = |id: &str, from: Option<&str>, to: Option<&str>, len: i64| Transition {
            id: id.into(),
            from: from.map(str::to_string),
            to: to.map(str::to_string),
            before: len,
            after: len,
            otio: Kept::default(),
        };
        let mut base = Transitions::default();
        base.push(tr("x1", Some("c1"), Some("c2"), 8));
        base.push(tr("x2", Some("c2"), Some("c3"), 10));

        let mut appended = base.clone();
        appended.push(tr("x3", Some("c3"), Some("c4"), 12));

        let mut handed = base.clone();
        handed.hand_over("c2", "c9", false);

        let mut suffix_rm = appended.clone();
        suffix_rm.retain(|x| x.id != "x3");

        let mut middle_rm = appended.clone();
        middle_rm.retain(|x| x.id != "x2");

        let mut dup = appended.clone();
        dup.push(tr("x1", Some("c4"), None, 6));

        for (a, b) in [
            (&Transitions::default(), &base),
            (&base, &Transitions::default()),
            (&base, &appended),
            (&base, &handed),
            (&appended, &suffix_rm),
            (&appended, &middle_rm),
            (&base, &dup),
        ] {
            let wrap = |t: &Transitions| {
                Tracks::from(vec![Track {
                    transitions: t.clone(),
                    ..Track::new("V1", TrackKind::Video)
                }])
            };
            let (ta, tb) = (wrap(a), wrap(b));
            let (ja, jb) = (ta.at(0).to_track(), tb.at(0).to_track());
            assert_eq!(
                track_change(ta.at(0), tb.at(0), &[], &[]),
                Change::between(&to_value(&ja), &to_value(&jb))
            );
        }
    }
}
