use std::collections::{HashMap, HashSet};
use vidcut_project::model::{ChangedId, MediaId, SheetId, Timed};

use serde::Deserialize;
use serde_json::Value;

use vidcut_commands::{
    Changes, EditCommand, ProjectCommand, Request, SubtitlesCommand, TimelineCommand,
};
use vidcut_project::change::{Change, ItemList};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{
    Clip, ClipId, Clips, Compound, Duck, Edited, Marker, Media, MediaPool, NamedSubtitleTrack,
    NamedTrack, Project, RowMut, Spot, SubtitleTrack, SubtitleTrackId, Subtitles, Timeline,
    TrackDynamics, TrackId, TrackKind, Tracks,
};
use vidcut_project::shared::{Shared, SharedVec};

use super::*;

pub fn moved_to(request: &Request, result: &Value, p: &Project, sheet_id: &SheetId) -> Option<i64> {
    let moves = match request {
        Request::Subtitles(SubtitlesCommand::SubtitlesImport { .. })
        | Request::Project(ProjectCommand::ProjectSet(_))
        | Request::Timeline(TimelineCommand::TimelineSet(_))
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
    let id = |v: &Value| ClipId::deserialize(v).ok();
    let placed: Vec<ClipId> = match &result["clips"] {
        Value::Array(ids) => ids.iter().filter_map(id).collect(),
        _ => id(&result["clip"]).into_iter().collect(),
    };
    placed
        .into_iter()
        .filter_map(|id| p.any_clip(sheet_id, id))
        .map(|c| c.end())
        .max()
}

pub(super) fn what(p: &Project, sheet_id: &SheetId, path: &[String]) -> String {
    for part in path.iter().rev() {
        if let Some(c) = part.parse().ok().and_then(|id| p.clip(sheet_id, id)) {
            return p.clip_name(&c).unwrap_or_else(|| part.clone());
        }
        if let Some(m) = part.parse().ok().and_then(|id| p.media(id)) {
            return m.name.clone();
        }
        let marker = part.parse().ok();
        if p.markers(sheet_id).iter().any(|k| Some(k.id) == marker)
            || p.track(sheet_id, part).is_some()
        {
            return part.clone();
        }
        if let Some(c) = part.parse().ok().and_then(|id| p.cue(sheet_id, id)) {
            return format!(
                "\"{}\"",
                vidcut_project::cue_text::plain(&c.text).replace('\n', " ")
            );
        }
        if let Some(at) = p.subtitle_index(sheet_id, part) {
            return p.subtitles(sheet_id)[at].display_name(at);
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

pub(super) fn changed(before: &mut Project, after: &mut Project) -> Option<Change> {
    let change = project_change(before, after);
    debug_assert_eq!(change, Change::between(&to_json(before), &to_json(after)));
    change
}

pub(super) fn project_change(a: &mut Project, b: &mut Project) -> Option<Change> {
    use std::mem::take;
    let media = (take(&mut a.media), take(&mut b.media));
    let (mut tl_a, mut k_a) = (take(&mut a.timelines), take(&mut a.compounds));
    let (mut tl_b, mut k_b) = (take(&mut b.timelines), take(&mut b.compounds));
    let mut stills = (take(&mut a.stills), take(&mut b.stills));
    let mut shared_nodes = (take(&mut a.shared_nodes), take(&mut b.shared_nodes));
    let mut memories = (take(&mut a.memories), take(&mut b.memories));
    let mut color_groups = (take(&mut a.color_groups), take(&mut b.color_groups));
    let mut groups = (take(&mut a.groups), take(&mut b.groups));
    let mut queue = (take(&mut a.queue), take(&mut b.queue));
    let rest = leaf(a, b);
    let lists = [
        ("media", media_change(&media.0, &media.1)),
        (
            "timelines",
            listed(&mut tl_a, &mut tl_b, |a, b| {
                Change::of_items(a, b, |t| &t.id, timeline_change)
            }),
        ),
        (
            "compounds",
            listed(&mut k_a, &mut k_b, |a, b| {
                Change::of_items(a, b, |k| &k.id, compound_change)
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
    (a.timelines, a.compounds) = (tl_a, k_a);
    (b.timelines, b.compounds) = (tl_b, k_b);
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
    subtitles: Option<(&Subtitles, &Subtitles)>,
    rest: Option<Change>,
    skip_empty_tracks: bool,
) -> Option<Change> {
    let tracks_change = tracks_change(tracks.0, tracks.1, skip_empty_tracks);
    let markers_change = listed_vec(markers.0, markers.1, |a, b| {
        Change::of_items(
            a,
            b,
            |k| &k.id,
            |a, b| moved_only(a, b, |k| &mut k.at, "at"),
        )
    });
    let subtitles_change = subtitles.filter(|(a, b)| a != b).and_then(|(a, b)| {
        listed_vec(&mut a.write(), &mut b.write(), |a, b| {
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

pub(super) fn timeline_change(a: &mut Timeline, b: &mut Timeline) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers, subtitles) = (
        (take(&mut a.sheet.tracks), take(&mut b.sheet.tracks)),
        (take(&mut a.sheet.markers), take(&mut b.sheet.markers)),
        (take(&mut a.subtitles), take(&mut b.subtitles)),
    );
    let named = |t: &Timeline, tracks: &Tracks| t.clone().named_by(tracks);
    let rest = leaf(&mut named(a, &tracks.0), &mut named(b, &tracks.1));
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        Some((&subtitles.0, &subtitles.1)),
        rest,
        false,
    );
    (a.sheet.tracks, b.sheet.tracks) = tracks;
    (a.sheet.markers, b.sheet.markers) = markers;
    (a.subtitles, b.subtitles) = subtitles;
    out
}

pub(super) fn compound_change(a: &mut Compound, b: &mut Compound) -> Option<Change> {
    use std::mem::take;
    if a == b {
        return None;
    }
    let (mut tracks, mut markers) = (
        (take(&mut a.sheet.tracks), take(&mut b.sheet.tracks)),
        (take(&mut a.sheet.markers), take(&mut b.sheet.markers)),
    );
    let rest = leaf(a, b);
    let out = tracks_markers_change(
        (&mut tracks.0, &mut tracks.1),
        (&mut markers.0, &mut markers.1),
        None,
        rest,
        true,
    );
    (a.sheet.tracks, b.sheet.tracks) = tracks;
    (a.sheet.markers, b.sheet.markers) = markers;
    out
}

fn tracks_change(a: &Tracks, b: &Tracks, skip_empty: bool) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    if skip_empty && (a.is_empty() || b.is_empty()) {
        let all = |t: &Tracks| (!t.is_empty()).then(|| to_value(t));
        let (before, after) = (all(a), all(b));
        return (before != after).then_some(Change::Set { before, after });
    }
    let ids = |t: &Tracks| t.iter().map(|t| t.place()).collect::<Vec<_>>();
    let (ia, ib) = (ids(a), ids(b));
    let edited = b.edited_by_place(a);
    let mut on: HashMap<(TrackKind, usize), Vec<Edited<'_>>> = HashMap::new();
    for e in edited {
        let (was, now) = (e.was.map(|x| x.place), e.now.map(|x| x.place));
        for place in was.into_iter().chain(now.filter(|_| was != now)) {
            on.entry(place).or_default().push(e);
        }
    }
    let on = |place| on.get(&place).map_or(&[][..], Vec::as_slice);
    Change::of_lists(
        &ia.iter().map(String::as_str).collect::<Vec<_>>(),
        &ib.iter().map(String::as_str).collect::<Vec<_>>(),
        |i| to_value(&a.write_track(i)),
        |i| to_value(&b.write_track(i)),
        |i, j| track_change((a, i), (b, j), on(b.at(j).spot())),
    )
}

pub(super) fn track_change(
    (tracks_a, i): (&Tracks, usize),
    (tracks_b, j): (&Tracks, usize),
    edited: &[Edited<'_>],
) -> Option<Change> {
    let (a, b) = (tracks_a.at(i), tracks_b.at(j));
    let place = b.spot();
    let over = |x: Option<Spot<'_>>| x.is_some_and(|x| x.layer > 0 && x.place == place);
    let layered =
        a.layers.len() != b.layers.len() || edited.iter().any(|e| over(e.was) || over(e.now));
    let rest = |tracks: &Tracks, at: usize| {
        let t = tracks.at(at);
        let mut head = match layered {
            true => t.without_clips(),
            false => t.bare(),
        };
        head.transitions.clear();
        tracks.write_head(at, head)
    };
    let (mut ha, mut hb) = (rest(tracks_a, i), rest(tracks_b, j));
    let transitions_change = (a.transitions != b.transitions)
        .then(|| {
            let (mut a, mut b) = (a.transitions.to_vec(), b.transitions.to_vec());
            listed_vec(&mut a, &mut b, |a, b| {
                Change::of_items(a, b, |x| &x.id, leaf)
            })
        })
        .flatten();
    let lists = [
        ("clips", clips_change(place, a.clips, b.clips, edited)),
        ("transitions", transitions_change),
    ];
    joined(leaf(&mut ha, &mut hb), lists)
}

fn clips_change(
    place: (TrackKind, usize),
    a: Clips<'_>,
    b: Clips<'_>,
    edited: &[Edited<'_>],
) -> Option<Change> {
    let here = |x: &Spot<'_>| x.layer == 0 && x.place == place;
    let at = |row: Clips<'_>, c: Timed<&Clip>| row.position_of(c).expect("a clip of the row");
    let (mut removed, mut added, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    for e in edited {
        match (e.was.filter(here), e.now.filter(here)) {
            (Some(x), Some(y)) => kept.push((at(a, x.clip), at(b, y.clip), x.clip, y.clip)),
            (Some(x), None) => removed.push((at(a, x.clip), x.clip)),
            (None, Some(y)) => added.push((at(b, y.clip), y.clip)),
            (None, None) => {}
        }
    }
    removed.sort_unstable_by_key(|x| x.0);
    added.sort_unstable_by_key(|x| x.0);
    kept.sort_unstable_by_key(|x| x.1);
    let rank =
        |at: usize, other: &[(usize, Timed<&Clip>)]| at - other.partition_point(|x| x.0 < at);
    let swapped = (kept.iter()).any(|&(i, j, ..)| rank(i, &removed) != rank(j, &added));
    let order = swapped.then(|| {
        let left = |row: Clips<'_>, gone: &[(usize, Timed<&Clip>)]| {
            let mut gone = gone.iter().map(|x| x.0).peekable();
            let clips = row.iter().enumerate();
            let clips = clips.filter(|(i, _)| gone.next_if_eq(i).is_none());
            clips.map(|(_, c)| c.id).collect()
        };
        (left(a, &removed), left(b, &added))
    });
    let changed = (kept.iter())
        .filter_map(|&(_, j, x, y)| {
            let change = clip_change(x, y)?;
            Some((rank(j, &added), y.id, change))
        })
        .collect();
    let json = |list: Vec<(usize, Timed<&Clip>)>| -> Vec<(usize, Value)> {
        list.into_iter().map(|(at, c)| (at, to_value(&c))).collect()
    };
    Change::of_edits(json(removed), json(added), order, changed)
}

fn media_change(a: &MediaPool, b: &MediaPool) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    let (a, b): (Vec<&Media>, Vec<&Media>) = (a.iter().collect(), b.iter().collect());
    changed_items(&a, &b, |m| m.id.to_string(), leaf)
}

fn changed_items<T: serde::Serialize + Clone + PartialEq>(
    a: &[&T],
    b: &[&T],
    id: impl Fn(&T) -> String,
    each: impl Fn(&mut T, &mut T) -> Option<Change>,
) -> Option<Change> {
    let (ia, ib): (Vec<String>, Vec<String>) = (
        a.iter().map(|x| id(x)).collect(),
        b.iter().map(|x| id(x)).collect(),
    );
    Change::of_lists(
        &ia.iter().map(String::as_str).collect::<Vec<_>>(),
        &ib.iter().map(String::as_str).collect::<Vec<_>>(),
        |i| to_value(a[i]),
        |i| to_value(b[i]),
        |i, j| {
            let same = std::ptr::eq(a[i], b[j]) || a[i] == b[j];
            (!same).then(|| each(&mut a[i].clone(), &mut b[j].clone()))?
        },
    )
}

pub(super) fn subtitle_track_change(
    a: &mut NamedSubtitleTrack,
    b: &mut NamedSubtitleTrack,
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

pub type Chain = Vec<(usize, Vec<Shared<Entry>>)>;

pub(crate) fn climb(
    chain: &[(usize, Vec<Shared<Entry>>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
) -> Result<usize> {
    climb_with_pg(chain, project, last, moved, None)
}

pub(super) fn climb_with_pg(
    chain: &[(usize, Vec<Shared<Entry>>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
    mut pg_ops: Option<&mut Vec<(vidcut_project::model::PowerGradesDelta, bool)>>,
) -> Result<usize> {
    let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
    let mut at = chain.first().map_or(0, |c| c.0);
    let mut placed: &[Shared<Entry>] = &[];
    for (k, (inner, entries)) in chain.iter().enumerate() {
        if k > 0 {
            for e in placed[*inner..].iter().rev() {
                e.change.step(project, false).map_err(fits)?;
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
            e.change.step(project, true).map_err(fits)?;
            if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                dst.push(((**pg).clone(), true));
            }
        }
        moved.extend(entries[..take].iter().cloned().map(Moved::Step));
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
    let mut timelines = std::mem::take(&mut p.timelines);
    let mut compounds = std::mem::take(&mut p.compounds);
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
    (p.timelines, p.compounds) = (timelines, compounds);
    stepped
}

pub(super) fn tracks_markers_step(
    tracks: &mut Tracks,
    markers: &mut SharedVec<Marker>,
    mut subtitles: Option<&mut Subtitles>,
    lists: &[(&str, &Change)],
    forward: bool,
) -> std::result::Result<(), String> {
    use vidcut_project::change::{apply_json, shift_json};
    for &(name, c) in lists {
        match name {
            "tracks" => {
                let mut list = TrackList {
                    tracks: &mut *tracks,
                    refs: Vec::new(),
                };
                c.apply_to_list(&mut list, forward)?;
                list.read_refs()?;
            }
            "subtitles" => {
                if let Some(subs) = subtitles.as_deref_mut() {
                    c.apply_to_list(&mut SubtitleList(subs), forward)?;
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
    use std::mem::take;
    let (mut tracks, mut markers, mut subtitles) = (
        take(&mut t.sheet.tracks),
        take(&mut t.sheet.markers),
        take(&mut t.subtitles),
    );
    let mut named = t.clone().named_by(&tracks);
    if !rest.is_empty() {
        apply_json(&mut named, &Change::Fields(rest), forward)?;
    }
    tracks_markers_step(
        &mut tracks,
        &mut markers,
        Some(&mut subtitles),
        &lists,
        forward,
    )?;
    (named.sheet.tracks, named.sheet.markers, named.subtitles) = (tracks, markers, subtitles);
    *t = named.read().map_err(|e| e.message)?;
    Ok(())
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
        let kept = (take(&mut k.sheet.tracks), take(&mut k.sheet.markers));
        apply_json(k, &Change::Fields(rest), forward)?;
        (k.sheet.tracks, k.sheet.markers) = kept;
    }
    tracks_markers_step(
        &mut k.sheet.tracks,
        &mut k.sheet.markers,
        None,
        &lists,
        forward,
    )
}

pub(super) fn subtitle_track_step(
    s: &mut NamedSubtitleTrack,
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

type TrackRefs = (Option<Duck<String>>, Option<TrackDynamics<String>>);

struct TrackList<'a> {
    tracks: &'a mut Tracks,
    refs: Vec<(TrackId, TrackRefs)>,
}

impl TrackList<'_> {
    fn read_refs(self) -> std::result::Result<(), String> {
        for (id, (duck, dynamics)) in self.refs {
            let at = (self.tracks.index_of(id)).ok_or("a changed track is gone")?;
            (self.tracks.read_refs(at, duck, dynamics)).map_err(|e| e.message)?;
        }
        Ok(())
    }
}

impl ItemList for TrackList<'_> {
    type Id = String;

    fn ids(&self) -> Vec<String> {
        self.tracks.iter().map(|t| t.place()).collect()
    }

    fn set(&mut self, all: Value) -> std::result::Result<(), String> {
        *self.tracks = read(all)?;
        self.refs.clear();
        Ok(())
    }

    fn change(
        &mut self,
        at: usize,
        change: &Change,
        forward: bool,
    ) -> std::result::Result<(), String> {
        let id = self.tracks.at(at).id;
        let refs = track_step(self.tracks, at, change, forward)?;
        self.refs.extend(refs.map(|r| (id, r)));
        Ok(())
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> std::result::Result<(), String> {
        let head = self.tracks.at(at).bare();
        let (id, duck, dynamics) = (head.id, head.duck.clone(), head.dynamics.clone());
        let mut named = self.tracks.write_head(at, head);
        vidcut_project::change::shift_json(&mut named, field, by)?;
        let head = named.with_refs(id, duck, dynamics);
        self.tracks.track_mut(at).set_head(head);
        Ok(())
    }

    fn keep(&mut self, keep: impl Fn(&String) -> bool) {
        let gone: Vec<TrackId> = (self.tracks.iter())
            .filter(|t| !keep(&t.place()))
            .map(|t| t.id)
            .collect();
        self.tracks.retain(|t| !gone.contains(&t.id));
    }

    fn arrange(&mut self, from: &[usize]) {
        self.tracks.arrange(from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> std::result::Result<(), String> {
        for (at, item) in items {
            let mut named: NamedTrack = read(item)?;
            let refs = (named.duck.take(), named.dynamics.take());
            let id = self.tracks.new_id();
            self.tracks.insert(at, named.with_refs(id, None, None));
            self.refs.push((id, refs));
        }
        Ok(())
    }
}

struct SubtitleList<'a>(&'a mut Subtitles);

impl ItemList for SubtitleList<'_> {
    type Id = String;

    fn ids(&self) -> Vec<String> {
        (0..self.0.len()).map(SubtitleTrack::place).collect()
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
        let t = &mut self.0[at];
        let (id, mut named) = (t.id, t.named(at));
        subtitle_track_step(&mut named, change, forward)?;
        *t = named.with_id(id);
        Ok(())
    }

    fn shift(&mut self, at: usize, field: &str, by: i64) -> std::result::Result<(), String> {
        let t = &mut self.0[at];
        let (id, mut named) = (t.id, t.named(at));
        vidcut_project::change::shift_json(&mut named, field, by)?;
        *t = named.with_id(id);
        Ok(())
    }

    fn keep(&mut self, keep: impl Fn(&String) -> bool) {
        let gone: Vec<SubtitleTrackId> = (self.0.iter().enumerate())
            .filter(|&(at, _)| !keep(&SubtitleTrack::place(at)))
            .map(|(_, t)| t.id)
            .collect();
        self.0.retain(|t| !gone.contains(&t.id));
    }

    fn arrange(&mut self, from: &[usize]) {
        self.0.arrange(from);
    }

    fn insert(&mut self, items: Vec<(usize, Value)>) -> std::result::Result<(), String> {
        for (at, item) in items {
            let named: NamedSubtitleTrack = read(item)?;
            let id = self.0.new_id();
            self.0.insert(at, named.with_id(id));
        }
        Ok(())
    }
}

struct MediaList<'a>(&'a mut MediaPool);

impl ItemList for MediaList<'_> {
    type Id = MediaId;

    fn ids(&self) -> Vec<MediaId> {
        self.0.iter().map(|m| m.id).collect()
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

    fn keep(&mut self, keep: impl Fn(&MediaId) -> bool) {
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
    type Id = ClipId;

    fn ids(&self) -> Vec<ClipId> {
        self.0.view().iter().map(|c| c.id).collect()
    }

    fn set(&mut self, all: Value) -> std::result::Result<(), String> {
        self.0.replace(read::<Vec<Timed>>(all)?);
        Ok(())
    }

    fn change(
        &mut self,
        at: usize,
        change: &Change,
        forward: bool,
    ) -> std::result::Result<(), String> {
        let mut c = self.0.edit(at);
        let mut t = c.view().cloned();
        clip_step(&mut t, change, forward)?;
        c.start = t.start;
        if *c != t.clip {
            *c = t.clip;
        }
        Ok(())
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

    fn keep(&mut self, keep: impl Fn(&ClipId) -> bool) {
        self.0.retain(|c| keep(&c.id));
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

fn track_step(
    tracks: &mut Tracks,
    at: usize,
    change: &Change,
    forward: bool,
) -> std::result::Result<Option<TrackRefs>, String> {
    use std::mem::take;
    use vidcut_project::change::{apply_json, shift_json};
    let Change::Fields(fields) = change else {
        return Err(format!("no change of track {}", tracks.at(at).place()));
    };
    let (lists, rest) = split_fields(fields, &["clips", "transitions"]);
    let mut refs = None;
    if !rest.is_empty() {
        let layered = rest.contains_key("layers");
        let view = tracks.at(at);
        let id = view.id;
        let head = match layered {
            true => view.without_clips(),
            false => view.bare(),
        };
        let mut head = tracks.write_head(at, head);
        let transitions = take(&mut head.transitions);
        apply_json(&mut head, &Change::Fields(rest), forward)?;
        head.transitions = transitions;
        refs = Some((head.duck.take(), head.dynamics.take()));
        let mut head = head.with_refs(id, None, None);
        let mut t = tracks.track_mut(at);
        if layered {
            let layers = take(&mut head.layers);
            t.set_layers(layers.into_iter().map(SharedVec::into_vec).collect());
        }
        t.set_head(head);
    }
    let mut t = tracks.track_mut(at);
    for (name, c) in lists {
        match name {
            "clips" => c.apply_to_list(&mut ClipList(t.clips()), forward)?,
            _ => t.transitions.change(|list| {
                c.apply_to_items(list, forward, |x| &x.id, apply_json, shift_json)
            })?,
        }
    }
    Ok(refs)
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

pub(super) fn clip_change(a: Timed<&Clip>, b: Timed<&Clip>) -> Option<Change> {
    if a.same_clip(b) {
        return (a.start != b.start).then(|| shifted("start", a.start, b.start));
    }
    let (a, b) = (&mut a.cloned(), &mut b.cloned());
    let same_pic = match (&a.picture, &b.picture) {
        (None, None) => true,
        (Some(pa), Some(pb)) => Shared::ptr_eq(pa, pb) || pa == pb,
        _ => false,
    };
    if same_pic {
        (a.picture, b.picture) = (None, None);
    }
    leaf(a, b)
}

fn shifted(field: &str, was: i64, is: i64) -> Change {
    let set = Change::Set {
        before: Some(was.into()),
        after: Some(is.into()),
    };
    Change::Fields([(field.to_string(), set)].into())
}

pub(super) fn clip_step(
    c: &mut Timed,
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

pub(super) fn label_of(
    request: &Request,
    project: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
) -> String {
    let json = serde_json::to_value(request).unwrap_or_default();
    let method = json["method"]
        .as_str()
        .map_or_else(|| request.method(), String::from);
    crate::describe::describe_at(sheet_id, &method, &json["params"], Some(project), playhead)
}

pub(super) fn diff(before: &Project, sheet_id: &SheetId, after: &Project) -> Changes {
    #[derive(PartialEq)]
    enum Named<'a> {
        Media(&'a Media),
        Marker(&'a vidcut_project::model::Marker),
        Cue(usize, &'a vidcut_project::model::Cue),
        Group(&'a vidcut_project::model::SyncGroup),
        Still(&'a vidcut_project::model::Still),
        Album(&'a vidcut_project::model::Album),
        ColorGroup(&'a vidcut_project::model::ColorGroup),
        Timeline(
            &'a str,
            &'a str,
            (vidcut_project::time::Rational, bool, i64),
            Option<vidcut_project::model::Canvas>,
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
        subs: HashSet<usize>,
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
        for (at, t) in p.subtitles(sheet_id).iter().enumerate() {
            if skip.subs.contains(&at) {
                continue;
            }
            for c in &t.cues {
                m.insert(ChangedId::Cue(c.id), Named::Cue(at, c));
            }
        }
        m
    }
    let same = before.sheet_key() == after.sheet_key() && before.open_sheet() == *sheet_id;
    let edited = match same {
        true => after
            .tracks(sheet_id)
            .edited_by_place(before.tracks(sheet_id)),
        false => Vec::new(),
    };
    let mut skip_subs = HashSet::new();
    if same {
        if std::ptr::eq(before.subtitles(sheet_id), after.subtitles(sheet_id)) {
            skip_subs.extend(0..before.subtitles(sheet_id).len());
        } else {
            for (at, bs) in before.subtitles(sheet_id).iter().enumerate() {
                if after
                    .subtitles(sheet_id)
                    .get(at)
                    .is_some_and(|as_| SharedVec::ptr_eq(&bs.cues, &as_.cues))
                {
                    skip_subs.insert(at);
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
