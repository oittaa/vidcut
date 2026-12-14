use std::collections::{HashMap, HashSet};

use serde_json::Value;

use vidcut_commands::{Changes, EditCommand, Request, SubtitlesCommand};
use vidcut_project::change::{Change, ItemList};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{
    Clip, ClipCache, ClipRetime, Clips, Compound, Edited, Marker, Media, MediaPool, Project,
    RowMut, Spot, SubtitleTrack, Timeline, TrackMut, TrackView, Tracks,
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
        .map(vidcut_project::model::Clip::end)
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

pub(super) fn changed(before: &mut Project, after: &mut Project) -> Option<Change> {
    let change = project_change(before, after);
    debug_assert_eq!(change, Change::between(&to_json(before), &to_json(after)));
    change
}

pub(super) fn project_change(a: &mut Project, b: &mut Project) -> Option<Change> {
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

pub(super) fn timeline_change(a: &mut Timeline, b: &mut Timeline) -> Option<Change> {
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
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
    (a.subtitles, b.subtitles) = subtitles;
    out
}

pub(super) fn compound_change(a: &mut Compound, b: &mut Compound) -> Option<Change> {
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
    );
    (a.tracks, b.tracks) = tracks;
    (a.markers, b.markers) = markers;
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
    let ids = |t: &Tracks| t.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let (ia, ib) = (ids(a), ids(b));
    let edited = b.edited(a);
    let mut on: HashMap<&str, Vec<Edited<'_>>> = HashMap::new();
    for e in edited {
        let (was, now) = (e.was.map(|x| x.track), e.now.map(|x| x.track));
        for track in was.into_iter().chain(now.filter(|_| was != now)) {
            on.entry(track).or_default().push(e);
        }
    }
    let on = |track: &str| on.get(track).map_or(&[][..], Vec::as_slice);
    Change::of_lists(
        &ia.iter().map(String::as_str).collect::<Vec<_>>(),
        &ib.iter().map(String::as_str).collect::<Vec<_>>(),
        |i| to_value(&a.at(i).to_track()),
        |i| to_value(&b.at(i).to_track()),
        |i, j| track_change(a.at(i), b.at(j), on(&b.at(j).id)),
    )
}

pub(super) fn track_change(
    a: TrackView<'_>,
    b: TrackView<'_>,
    edited: &[Edited<'_>],
) -> Option<Change> {
    let over = |x: Option<Spot<'_>>| x.is_some_and(|x| x.layer > 0 && x.track == b.id);
    let layered =
        a.layers.len() != b.layers.len() || edited.iter().any(|e| over(e.was) || over(e.now));
    let rest = |t: TrackView<'_>| {
        let mut head = match layered {
            true => t.without_clips(),
            false => t.bare(),
        };
        head.transitions.clear();
        head
    };
    let (mut ha, mut hb) = (rest(a), rest(b));
    let transitions_change = (a.transitions != b.transitions)
        .then(|| {
            let (mut a, mut b) = (a.transitions.to_vec(), b.transitions.to_vec());
            listed_vec(&mut a, &mut b, |a, b| {
                Change::of_items(a, b, |x| &x.id, leaf)
            })
        })
        .flatten();
    let lists = [
        ("clips", clips_change(&b.id, a.clips, b.clips, edited)),
        ("transitions", transitions_change),
    ];
    joined(leaf(&mut ha, &mut hb), lists)
}

fn clips_change(track: &str, a: Clips<'_>, b: Clips<'_>, edited: &[Edited<'_>]) -> Option<Change> {
    let here = |x: &Spot<'_>| x.layer == 0 && x.track == track;
    let at = |row: Clips<'_>, c: &Clip| row.position_of(c).expect("a clip of the row");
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
    let rank = |at: usize, other: &[(usize, &Clip)]| at - other.partition_point(|x| x.0 < at);
    let swapped = (kept.iter()).any(|&(i, j, ..)| rank(i, &removed) != rank(j, &added));
    let order = swapped.then(|| {
        let left = |row: Clips<'_>, gone: &[(usize, &Clip)]| {
            let mut gone = gone.iter().map(|x| x.0).peekable();
            let clips = row.iter().enumerate();
            let clips = clips.filter(|(i, _)| gone.next_if_eq(i).is_none());
            clips.map(|(_, c)| c.id.clone()).collect()
        };
        (left(a, &removed), left(b, &added))
    });
    let changed = (kept.iter())
        .filter_map(|&(_, j, x, y)| {
            let change = clip_change(x, y)?;
            Some((rank(j, &added), y.id.as_str(), change))
        })
        .collect();
    let json = |list: Vec<(usize, &Clip)>| -> Vec<(usize, Value)> {
        list.into_iter().map(|(at, c)| (at, to_value(c))).collect()
    };
    Change::of_edits(json(removed), json(added), order, changed)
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
                .map(|e| Moved::Step(Box::new(e.clone()))),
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
    fn len(&self) -> usize {
        self.0.len()
    }

    fn id_at(&self, at: usize) -> &str {
        self.0.at(at).head.id.as_str()
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|t| t.id == id)
    }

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
    fn len(&self) -> usize {
        self.0.len()
    }

    fn id_at(&self, at: usize) -> &str {
        &self.0.at(at).id
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.0.no(id).map(|no| no.index())
    }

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
    fn len(&self) -> usize {
        self.0.len()
    }

    fn id_at(&self, at: usize) -> &str {
        self.0.id_at(at)
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.0.position(id)
    }

    fn ids(&self) -> Vec<String> {
        self.0.view().iter().map(|c| c.id.clone()).collect()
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
        clip_step(&mut self.0.edit(at), change, forward)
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

    fn set_field(
        &mut self,
        at: usize,
        field: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        forward: bool,
    ) -> std::result::Result<(), String> {
        let target = if forward { after } else { before };
        let mut c = self.0.edit(at);
        if try_set_clip_field(&mut c, field, target)? {
            return Ok(());
        }
        let change = Change::Fields(
            [(
                field.to_string(),
                Change::Set {
                    before: before.cloned(),
                    after: after.cloned(),
                },
            )]
            .into(),
        );
        clip_step(&mut c, &change, forward)
    }

    fn keep(&mut self, keep: impl Fn(&str) -> bool) {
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

pub(super) fn clip_change(a: &Clip, b: &Clip) -> Option<Change> {
    let mut fields = std::collections::BTreeMap::new();
    if a.id != b.id {
        set_field(
            &mut fields,
            "id",
            Some(to_value(&a.id)),
            Some(to_value(&b.id)),
        );
    }
    if a.media != b.media {
        set_field(
            &mut fields,
            "media",
            Some(to_value(&a.media)),
            Some(to_value(&b.media)),
        );
    }
    if a.start != b.start {
        set_field(
            &mut fields,
            "start",
            Some(a.start.into()),
            Some(b.start.into()),
        );
    }
    if a.duration != b.duration {
        set_field(
            &mut fields,
            "duration",
            Some(a.duration.into()),
            Some(b.duration.into()),
        );
    }
    if a.source_in != b.source_in {
        set_field(
            &mut fields,
            "source_in",
            Some(a.source_in.into()),
            Some(b.source_in.into()),
        );
    }
    if a.phase != b.phase {
        set_field(
            &mut fields,
            "phase",
            (a.phase != 0.0).then(|| to_value(&a.phase)),
            (b.phase != 0.0).then(|| to_value(&b.phase)),
        );
    }
    if a.video != b.video {
        set_field(
            &mut fields,
            "video",
            Some(a.video.into()),
            Some(b.video.into()),
        );
    }
    opt_change(&mut fields, "audio", a.audio.as_ref(), b.audio.as_ref());
    if a.enabled != b.enabled {
        set_field(
            &mut fields,
            "enabled",
            Some(a.enabled.into()),
            Some(b.enabled.into()),
        );
    }
    opt_set(&mut fields, "name", a.name.as_ref(), b.name.as_ref());
    opt_change(
        &mut fields,
        "effects",
        a.effects.as_ref(),
        b.effects.as_ref(),
    );
    opt_change(
        &mut fields,
        "generator",
        a.generator.as_ref(),
        b.generator.as_ref(),
    );
    opt_change(&mut fields, "title", a.title.as_ref(), b.title.as_ref());
    if a.adjustment != b.adjustment {
        set_field(
            &mut fields,
            "adjustment",
            a.adjustment.then_some(Value::Bool(true)),
            b.adjustment.then_some(Value::Bool(true)),
        );
    }
    let same_pic = match (&a.picture, &b.picture) {
        (None, None) => true,
        (Some(pa), Some(pb)) => Shared::ptr_eq(pa, pb) || pa == pb,
        _ => false,
    };
    if !same_pic {
        opt_change(
            &mut fields,
            "picture",
            a.picture.as_deref(),
            b.picture.as_deref(),
        );
    }
    opt_set(
        &mut fields,
        "compound",
        a.compound.as_ref(),
        b.compound.as_ref(),
    );
    opt_change(&mut fields, "speed", a.speed.as_ref(), b.speed.as_ref());
    if a.retime != b.retime {
        set_field(
            &mut fields,
            "retime",
            (a.retime != ClipRetime::Project).then(|| to_value(&a.retime)),
            (b.retime != ClipRetime::Project).then(|| to_value(&b.retime)),
        );
    }
    opt_set(&mut fields, "color", a.color.as_ref(), b.color.as_ref());
    if a.render_cache != b.render_cache {
        set_field(
            &mut fields,
            "render_cache",
            (a.render_cache != ClipCache::Auto).then(|| to_value(&a.render_cache)),
            (b.render_cache != ClipCache::Auto).then(|| to_value(&b.render_cache)),
        );
    }
    opt_set(&mut fields, "link", a.link.as_ref(), b.link.as_ref());
    opt_set(
        &mut fields,
        "linked_at",
        a.linked_at.as_ref(),
        b.linked_at.as_ref(),
    );
    opt_set(
        &mut fields,
        "color_group",
        a.color_group.as_ref(),
        b.color_group.as_ref(),
    );
    opt_set(&mut fields, "angle", a.angle.as_ref(), b.angle.as_ref());
    opt_change(
        &mut fields,
        "versions",
        a.versions.as_ref(),
        b.versions.as_ref(),
    );
    opt_change(&mut fields, "takes", a.takes.as_ref(), b.takes.as_ref());
    opt_change(
        &mut fields,
        "camera_raw",
        a.camera_raw.as_ref(),
        b.camera_raw.as_ref(),
    );
    if a.rendered != b.rendered {
        set_field(
            &mut fields,
            "rendered",
            a.rendered.then_some(Value::Bool(true)),
            b.rendered.then_some(Value::Bool(true)),
        );
    }
    opt_set(
        &mut fields,
        "grade_modified",
        a.grade_modified.as_ref(),
        b.grade_modified.as_ref(),
    );
    if a.sound_channels != b.sound_channels {
        set_field(
            &mut fields,
            "sound_channels",
            (!a.sound_channels.is_empty()).then(|| to_value(&a.sound_channels)),
            (!b.sound_channels.is_empty()).then(|| to_value(&b.sound_channels)),
        );
    }
    if a.markers != b.markers {
        let change = match (a.markers.is_empty(), b.markers.is_empty()) {
            (false, false) => Change::between(&to_value(&a.markers), &to_value(&b.markers)),
            _ => Some(Change::Set {
                before: (!a.markers.is_empty()).then(|| to_value(&a.markers)),
                after: (!b.markers.is_empty()).then(|| to_value(&b.markers)),
            }),
        };
        if let Some(c) = change {
            fields.insert("markers".to_string(), c);
        }
    }
    (!fields.is_empty()).then_some(Change::Fields(fields))
}

fn set_field(
    fields: &mut std::collections::BTreeMap<String, Change>,
    name: &str,
    before: Option<Value>,
    after: Option<Value>,
) {
    fields.insert(name.to_string(), Change::Set { before, after });
}

fn opt_set<T: serde::Serialize + PartialEq>(
    fields: &mut std::collections::BTreeMap<String, Change>,
    name: &str,
    a: Option<&T>,
    b: Option<&T>,
) {
    if a != b {
        set_field(fields, name, a.map(to_value), b.map(to_value));
    }
}

fn opt_change<T: serde::Serialize + PartialEq>(
    fields: &mut std::collections::BTreeMap<String, Change>,
    name: &str,
    a: Option<&T>,
    b: Option<&T>,
) {
    if a == b {
        return;
    }
    let change = match (a, b) {
        (Some(x), Some(y)) => Change::between(&to_value(x), &to_value(y)),
        _ => Some(Change::Set {
            before: a.map(to_value),
            after: b.map(to_value),
        }),
    };
    if let Some(c) = change {
        fields.insert(name.to_string(), c);
    }
}

fn shifted(field: &str, was: i64, is: i64) -> Change {
    let set = Change::Set {
        before: Some(was.into()),
        after: Some(is.into()),
    };
    Change::Fields([(field.to_string(), set)].into())
}

fn try_set_clip_field(
    c: &mut Clip,
    field: &str,
    to: Option<&Value>,
) -> std::result::Result<bool, String> {
    let need = || to.ok_or_else(|| format!("missing {field} for {}", c.id));
    match field {
        "id" => c.id = read(need()?.clone())?,
        "media" => c.media = read(need()?.clone())?,
        "start" => c.start = read(need()?.clone())?,
        "duration" => c.duration = read(need()?.clone())?,
        "source_in" => c.source_in = read(need()?.clone())?,
        "phase" => c.phase = to.map(|v| read(v.clone())).transpose()?.unwrap_or(0.0),
        "video" => c.video = read(need()?.clone())?,
        "audio" => c.audio = to.map(|v| read(v.clone())).transpose()?,
        "enabled" => c.enabled = read(need()?.clone())?,
        "name" => c.name = to.map(|v| read(v.clone())).transpose()?,
        "effects" => c.effects = to.map(|v| read(v.clone())).transpose()?,
        "generator" => c.generator = to.map(|v| read(v.clone())).transpose()?,
        "title" => c.title = to.map(|v| read(v.clone())).transpose()?,
        "adjustment" => c.adjustment = to.map(|v| read(v.clone())).transpose()?.unwrap_or(false),
        "picture" => c.picture = to.map(|v| read(v.clone()).map(Shared::new)).transpose()?,
        "compound" => c.compound = to.map(|v| read(v.clone())).transpose()?,
        "speed" => c.speed = to.map(|v| read(v.clone())).transpose()?,
        "retime" => c.retime = to.map(|v| read(v.clone())).transpose()?.unwrap_or_default(),
        "color" => c.color = to.map(|v| read(v.clone())).transpose()?,
        "render_cache" => {
            c.render_cache = to.map(|v| read(v.clone())).transpose()?.unwrap_or_default()
        }
        "link" => c.link = to.map(|v| read(v.clone())).transpose()?,
        "linked_at" => c.linked_at = to.map(|v| read(v.clone())).transpose()?,
        "color_group" => c.color_group = to.map(|v| read(v.clone())).transpose()?,
        "angle" => c.angle = to.map(|v| read(v.clone())).transpose()?,
        "versions" => c.versions = to.map(|v| read(v.clone())).transpose()?,
        "takes" => c.takes = to.map(|v| read(v.clone())).transpose()?,
        "camera_raw" => c.camera_raw = to.map(|v| read(v.clone())).transpose()?,
        "rendered" => c.rendered = to.map(|v| read(v.clone())).transpose()?.unwrap_or(false),
        "grade_modified" => c.grade_modified = to.map(|v| read(v.clone())).transpose()?,
        "sound_channels" => {
            c.sound_channels = to.map(|v| read(v.clone())).transpose()?.unwrap_or_default()
        }
        "markers" => c.markers = to.map(|v| read(v.clone())).transpose()?.unwrap_or_default(),
        _ => return Ok(false),
    }
    Ok(true)
}

pub(super) fn clip_step(
    c: &mut Clip,
    change: &Change,
    forward: bool,
) -> std::result::Result<(), String> {
    let Change::Fields(fields) = change else {
        return vidcut_project::change::apply_json(c, change, forward);
    };
    let mut rest = std::collections::BTreeMap::new();
    for (k, ch) in fields {
        if let Change::Set { before, after } = ch {
            let target = if forward { after } else { before };
            if try_set_clip_field(c, k, target.as_ref())? {
                continue;
            }
        }
        rest.insert(k.clone(), ch.clone());
    }
    if rest.is_empty() {
        return Ok(());
    }
    let has_pic = rest.contains_key("picture");
    let rest_change = Change::Fields(rest);
    if !has_pic {
        let pic = c.picture.take();
        let out = vidcut_project::change::apply_json(c, &rest_change, forward);
        c.picture = pic;
        return out;
    }
    vidcut_project::change::apply_json(c, &rest_change, forward)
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

pub(super) fn label_of_call(
    call: Option<&vidcut_commands::steps::Call>,
    request: &Request,
    project: &Project,
    playhead: Option<i64>,
) -> String {
    if let Some(c) = call {
        return crate::describe::describe_at(&c.method, &c.params, Some(project), playhead);
    }
    let json = serde_json::to_value(request).unwrap_or_default();
    let method = json["method"]
        .as_str()
        .map_or_else(|| request.method(), String::from);
    crate::describe::describe_at(&method, &json["params"], Some(project), playhead)
}

pub(super) fn diff(before: &Project, after: &Project) -> Changes {
    #[derive(PartialEq)]
    enum Named<'a> {
        Media(&'a Media),
        Clip(&'a str, usize, &'a Clip),
        Marker(&'a vidcut_project::model::Marker),
        Cue(&'a str, &'a vidcut_project::model::Cue),
        Group(&'a vidcut_project::model::SyncGroup),
        Still(&'a vidcut_project::model::Still),
        Album(&'a vidcut_project::model::Album),
        ColorGroup(&'a vidcut_project::model::ColorGroup),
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
    fn index<'a>(
        p: &'a Project,
        skip: &DiffSkip<'_>,
        clips: impl Iterator<Item = Spot<'a>>,
    ) -> HashMap<&'a str, Named<'a>> {
        let mut m: HashMap<&'a str, Named<'a>> = clips
            .map(|c| (c.clip.id.as_str(), Named::Clip(c.track, c.layer, c.clip)))
            .collect();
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
    let edited = match same {
        true => after.tracks.edited(&before.tracks),
        false => Vec::new(),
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
    let a = index(before, &skip, edited.iter().filter_map(|e| e.was));
    let b = index(after, &skip, edited.iter().filter_map(|e| e.now));
    let mut c = Changes::default();
    for (id, v) in &b {
        match a.get(id) {
            None => c.created.push(id.to_string()),
            Some(old) if old != v => c.modified.push(id.to_string()),
            _ => {}
        }
    }
    for id in a.keys() {
        if !b.contains_key(id) {
            c.deleted.push(id.to_string());
        }
    }
    let key = |s: &String| (s.chars().next(), s[1..].parse::<u64>().unwrap_or(0));
    c.created.sort_by_key(key);
    c.modified.sort_by_key(key);
    c.deleted.sort_by_key(key);
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Picture, Settings};

    #[test]
    fn native_clip_change_and_step_match_json_and_round_trip() {
        let _ = Project::new(Settings::default());
        let a = Clip {
            id: "c1".into(),
            media: "m1".into(),
            start: 10,
            duration: 100,
            enabled: true,
            retime: ClipRetime::Project,
            render_cache: ClipCache::Auto,
            ..Clip::default()
        };
        let b = Clip {
            start: 24,
            phase: 0.25,
            enabled: false,
            adjustment: true,
            rendered: true,
            retime: ClipRetime::Nearest,
            render_cache: ClipCache::Off,
            name: Some("Rename".into()),
            picture: Some(Shared::new(Picture {
                zoom: Some([1.5, 1.5]),
                ..Picture::default()
            })),
            sound_channels: vec![0, 1],
            grade_modified: Some(42),
            ..a.clone()
        };
        let delta = clip_change(&a, &b).unwrap();
        let expected = Change::between(&to_value(&a), &to_value(&b)).unwrap();
        assert_eq!(delta, expected);

        let mut forward = a.clone();
        clip_step(&mut forward, &delta, true).unwrap();
        assert_eq!(forward, b);
        clip_step(&mut forward, &delta, false).unwrap();
        assert_eq!(forward, a);
    }
}
