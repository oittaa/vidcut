use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use vidcut_commands::{Changes, EditCommand, Request, SubtitlesCommand};
use vidcut_project::change::{Change, ItemEdit, ItemList};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{
    Album, Bus, Clip, ClipCache, ClipFilter, ClipRetime, Clips, Compound, Edited, Grade, Kept,
    Marker, Marks, Media, MediaPool, MulticamAudio, NextIds, OfflineRef, OpenCompound, Project,
    RenderRange, RowMut, Settings, Sheet, Speakers, Spot, SubtitleStyle, SubtitleTrack, TapeMarks,
    Timeline, TimelineSettings, TrackMut, TrackView, Tracks, Vca,
};
use vidcut_project::shared::{Shared, SharedVec};
use vidcut_project::time::Rational;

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

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_true(v: &bool) -> bool {
    *v
}

#[derive(PartialEq, Serialize)]
struct ProjectLeaf<'a> {
    rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    edited: Option<u64>,
    settings: &'a Settings,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    recent: &'a [String],
    #[serde(skip_serializing_if = "<[OpenCompound]>::is_empty")]
    compound_path: &'a [OpenCompound],
    #[serde(skip_serializing_if = "TapeMarks::is_empty")]
    tape_marks: &'a TapeMarks,
    next_id: &'a NextIds,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    bins: &'a [String],
    #[serde(skip_serializing_if = "Speakers::is_empty")]
    speakers: &'a Speakers,
    albums: &'a [Album],
}

impl<'a> ProjectLeaf<'a> {
    fn of(p: &'a Project) -> Self {
        Self {
            rev: p.rev,
            edited: p.edited,
            settings: &p.settings,
            recent: &p.recent,
            compound_path: &p.compound_path,
            tape_marks: &p.tape_marks,
            next_id: &p.next_id,
            bins: &p.bins,
            speakers: &p.speakers,
            albums: &p.albums,
        }
    }
}

#[derive(PartialEq, Serialize)]
struct TimelineLeaf<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    start_tc: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<TimelineSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<&'a Grade>,
    #[serde(skip_serializing_if = "RenderRange::is_entire")]
    render: RenderRange,
    #[serde(skip_serializing_if = "ClipFilter::is_all")]
    clip_filter: &'a ClipFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    buses: Option<&'a [Bus]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    monitor: Option<&'a str>,
    #[serde(skip_serializing_if = "<[Vca]>::is_empty")]
    vcas: &'a [Vca],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    automation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    nested_end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_ref: Option<&'a OfflineRef>,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
}

impl<'a> TimelineLeaf<'a> {
    fn of(t: &'a Timeline, s: Sheet<'a>) -> Self {
        Self {
            id: &t.id,
            name: &t.name,
            bin: &t.bin,
            start_tc: t.start_tc,
            own: t.own,
            grade: t.grade.as_ref(),
            render: t.render,
            clip_filter: &t.clip_filter,
            buses: t.buses.as_deref(),
            monitor: t.monitor.as_deref(),
            vcas: &t.vcas,
            automation: t.automation,
            nested_end: t.nested_end,
            offline_ref: t.offline_ref.as_ref(),
            marks: s.marks,
        }
    }
}

#[derive(Serialize)]
struct TimelineFull<'a> {
    #[serde(flatten)]
    leaf: TimelineLeaf<'a>,
    tracks: &'a Tracks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "<[SubtitleTrack]>::is_empty")]
    subtitles: &'a [SubtitleTrack],
}

impl<'a> TimelineFull<'a> {
    fn of(t: &'a Timeline, s: Sheet<'a>) -> Self {
        Self {
            leaf: TimelineLeaf::of(t, s),
            tracks: s.tracks,
            markers: s.markers,
            subtitles: s.subtitles,
        }
    }
}

#[derive(PartialEq, Serialize)]
struct CompoundLeaf<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
    sequence_id: &'a str,
    fps: Rational,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    drop_frame: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    start_tc: i64,
    frames: i64,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_otio: Option<&'a Kept>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multicam: bool,
    #[serde(skip_serializing_if = "MulticamAudio::is_source")]
    multicam_audio: MulticamAudio,
}

impl<'a> CompoundLeaf<'a> {
    fn of(k: &'a Compound, s: Sheet<'a>) -> Self {
        Self {
            id: &k.id,
            name: &k.name,
            bin: &k.bin,
            removed: k.removed,
            sequence_id: &k.sequence_id,
            fps: k.fps,
            drop_frame: k.drop_frame,
            start_tc: k.start_tc,
            frames: k.frames,
            marks: s.marks,
            kept_otio: k.kept_otio.as_ref(),
            multicam: k.multicam,
            multicam_audio: k.multicam_audio,
        }
    }
}

#[derive(Serialize)]
struct CompoundFull<'a> {
    #[serde(flatten)]
    leaf: CompoundLeaf<'a>,
    #[serde(skip_serializing_if = "Tracks::is_empty")]
    tracks: &'a Tracks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
}

impl<'a> CompoundFull<'a> {
    fn of(k: &'a Compound, s: Sheet<'a>) -> Self {
        Self {
            leaf: CompoundLeaf::of(k, s),
            tracks: s.tracks,
            markers: s.markers,
        }
    }
}

#[derive(PartialEq, Serialize)]
struct SubtitleTrackLeaf<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: &'a Option<String>,
    shown: bool,
    #[serde(skip_serializing_if = "is_true")]
    destination: bool,
    locked: bool,
    #[serde(skip_serializing_if = "SubtitleStyle::is_empty")]
    style: &'a SubtitleStyle,
}

impl<'a> SubtitleTrackLeaf<'a> {
    fn of(s: &'a SubtitleTrack) -> Self {
        Self {
            id: &s.id,
            name: &s.name,
            language: &s.language,
            shown: s.shown,
            destination: s.destination,
            locked: s.locked,
            style: &s.style,
        }
    }
}

fn timeline_sheet<'a>(p: &'a Project, t: &'a Timeline) -> Sheet<'a> {
    if p.checked_out_timeline() == Some(t.id.as_str()) {
        Sheet {
            tracks: &p.tracks,
            marks: &p.marks,
            markers: &p.markers,
            subtitles: &p.subtitles,
        }
    } else {
        Sheet {
            tracks: &t.tracks,
            marks: &t.marks,
            markers: &t.markers,
            subtitles: &t.subtitles,
        }
    }
}

fn compound_sheet<'a>(p: &'a Project, k: &'a Compound) -> Sheet<'a> {
    if p.checked_out_compound() == Some(k.id.as_str()) {
        Sheet {
            tracks: &p.tracks,
            marks: &p.marks,
            markers: &p.markers,
            subtitles: &p.subtitles,
        }
    } else {
        Sheet {
            tracks: &k.tracks,
            marks: &k.marks,
            markers: &k.markers,
            subtitles: &[],
        }
    }
}

pub(super) fn changed(before: &Project, after: &Project) -> Option<Change> {
    let change = project_change(before, after);
    debug_assert_eq!(change, Change::between(&to_json(before), &to_json(after)));
    change
}

pub(super) fn project_change(a: &Project, b: &Project) -> Option<Change> {
    let rest = leaf(&ProjectLeaf::of(a), &ProjectLeaf::of(b));
    let tl_ia: Vec<&str> = a.timelines.iter().map(|t| t.id.as_str()).collect();
    let tl_ib: Vec<&str> = b.timelines.iter().map(|t| t.id.as_str()).collect();
    let k_ia: Vec<&str> = a.compounds.iter().map(|k| k.id.as_str()).collect();
    let k_ib: Vec<&str> = b.compounds.iter().map(|k| k.id.as_str()).collect();
    let timelines_change = match (a.timelines.is_empty(), b.timelines.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(
                &a.timelines
                    .iter()
                    .map(|t| TimelineFull::of(t, timeline_sheet(a, t)))
                    .collect::<Vec<_>>(),
            )),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(
                &b.timelines
                    .iter()
                    .map(|t| TimelineFull::of(t, timeline_sheet(b, t)))
                    .collect::<Vec<_>>(),
            )),
        }),
        (false, false)
            if SharedVec::ptr_eq(&a.timelines, &b.timelines)
                && a.checked_out_timeline() == b.checked_out_timeline() =>
        {
            a.checked_out_timeline().and_then(|id| {
                let idx = tl_ia.iter().position(|&x| x == id)?;
                let c = timeline_change(
                    &a.timelines[idx],
                    timeline_sheet(a, &a.timelines[idx]),
                    &b.timelines[idx],
                    timeline_sheet(b, &b.timelines[idx]),
                )?;
                Change::of_edits(Vec::new(), Vec::new(), None, vec![(idx, id, c)])
            })
        }
        (false, false) => Change::of_lists(
            &tl_ia,
            &tl_ib,
            |i| {
                to_value(&TimelineFull::of(
                    &a.timelines[i],
                    timeline_sheet(a, &a.timelines[i]),
                ))
            },
            |i| {
                to_value(&TimelineFull::of(
                    &b.timelines[i],
                    timeline_sheet(b, &b.timelines[i]),
                ))
            },
            |i, j| {
                timeline_change(
                    &a.timelines[i],
                    timeline_sheet(a, &a.timelines[i]),
                    &b.timelines[j],
                    timeline_sheet(b, &b.timelines[j]),
                )
            },
        ),
    };
    let compounds_change = match (a.compounds.is_empty(), b.compounds.is_empty()) {
        (true, true) => None,
        (false, true) => Some(Change::Set {
            before: Some(to_value(
                &a.compounds
                    .iter()
                    .map(|k| CompoundFull::of(k, compound_sheet(a, k)))
                    .collect::<Vec<_>>(),
            )),
            after: None,
        }),
        (true, false) => Some(Change::Set {
            before: None,
            after: Some(to_value(
                &b.compounds
                    .iter()
                    .map(|k| CompoundFull::of(k, compound_sheet(b, k)))
                    .collect::<Vec<_>>(),
            )),
        }),
        (false, false)
            if SharedVec::ptr_eq(&a.compounds, &b.compounds)
                && a.checked_out_compound() == b.checked_out_compound() =>
        {
            a.checked_out_compound().and_then(|id| {
                let idx = k_ia.iter().position(|&x| x == id)?;
                let c = compound_change(
                    &a.compounds[idx],
                    compound_sheet(a, &a.compounds[idx]),
                    &b.compounds[idx],
                    compound_sheet(b, &b.compounds[idx]),
                )?;
                Change::of_edits(Vec::new(), Vec::new(), None, vec![(idx, id, c)])
            })
        }
        (false, false) => Change::of_lists(
            &k_ia,
            &k_ib,
            |i| {
                to_value(&CompoundFull::of(
                    &a.compounds[i],
                    compound_sheet(a, &a.compounds[i]),
                ))
            },
            |i| {
                to_value(&CompoundFull::of(
                    &b.compounds[i],
                    compound_sheet(b, &b.compounds[i]),
                ))
            },
            |i, j| {
                compound_change(
                    &a.compounds[i],
                    compound_sheet(a, &a.compounds[i]),
                    &b.compounds[j],
                    compound_sheet(b, &b.compounds[j]),
                )
            },
        ),
    };
    let lists = [
        ("media", media_change(&a.media, &b.media)),
        ("timelines", timelines_change),
        ("compounds", compounds_change),
        (
            "stills",
            listed_vec(&a.stills, &b.stills, |a, b| {
                Change::of_items(a, b, |s| &s.id, leaf)
            }),
        ),
        (
            "shared_nodes",
            listed_vec(&a.shared_nodes, &b.shared_nodes, leaf),
        ),
        ("memories", listed_vec(&a.memories, &b.memories, leaf)),
        (
            "color_groups",
            listed_vec(&a.color_groups, &b.color_groups, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "groups",
            listed_vec(&a.groups, &b.groups, |a, b| {
                Change::of_items(a, b, |g| &g.id, leaf)
            }),
        ),
        (
            "queue",
            listed_vec(&a.queue, &b.queue, |a, b| {
                Change::of_items(a, b, |j| &j.id, leaf)
            }),
        ),
    ];
    joined(rest, lists)
}

pub(super) fn diff_vec<T: serde::Serialize + PartialEq>(
    a: &[T],
    b: &[T],
    items: impl FnOnce(&[T], &[T]) -> Option<Change>,
) -> Option<Change> {
    if a == b {
        return None;
    }
    items(a, b)
}

pub(super) fn listed<T: serde::Serialize + PartialEq>(
    a: &[T],
    b: &[T],
    items: impl FnOnce(&[T], &[T]) -> Option<Change>,
) -> Option<Change> {
    if a == b {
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
        (false, false) => items(a, b),
    }
}

pub(super) fn listed_vec<T: serde::Serialize + PartialEq>(
    a: &[T],
    b: &[T],
    items: impl FnOnce(&[T], &[T]) -> Option<Change>,
) -> Option<Change> {
    if a == b {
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
        (false, false) => items(a, b),
    }
}

pub(super) fn tracks_markers_change(
    tracks: (&Tracks, &Tracks),
    markers: (&[Marker], &[Marker]),
    subtitles: Option<(&[SubtitleTrack], &[SubtitleTrack])>,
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

fn timeline_change(a: &Timeline, sa: Sheet<'_>, b: &Timeline, sb: Sheet<'_>) -> Option<Change> {
    let rest = leaf(&TimelineLeaf::of(a, sa), &TimelineLeaf::of(b, sb));
    tracks_markers_change(
        (sa.tracks, sb.tracks),
        (sa.markers, sb.markers),
        Some((sa.subtitles, sb.subtitles)),
        rest,
        false,
    )
}

fn compound_change(a: &Compound, sa: Sheet<'_>, b: &Compound, sb: Sheet<'_>) -> Option<Change> {
    let rest = leaf(&CompoundLeaf::of(a, sa), &CompoundLeaf::of(b, sb));
    tracks_markers_change(
        (sa.tracks, sb.tracks),
        (sa.markers, sb.markers),
        None,
        rest,
        true,
    )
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
    let (ha, hb) = (rest(a), rest(b));
    let transitions_change = (!a.transitions.same(&b.transitions)
        && a.transitions != b.transitions)
        .then(|| {
            listed_vec(&a.transitions, &b.transitions, |a, b| {
                Change::of_items(a, b, |x| &x.id, leaf)
            })
        })
        .flatten();
    let lists = [
        ("clips", clips_change(&b.id, a.clips, b.clips, edited)),
        ("transitions", transitions_change),
    ];
    joined(leaf(&ha, &hb), lists)
}

fn classify_clip_edit(x: &Clip, y: &Clip) -> Option<ItemEdit<'static>> {
    if x.start != y.start && x.same_but_start(y) {
        return Some(ItemEdit::Shift {
            field: "start",
            was: x.start,
            by: y.start - x.start,
        });
    }
    if x.enabled != y.enabled && x.start == y.start && x.same_but_start_and_enabled(y) {
        return Some(ItemEdit::Set {
            field: "enabled",
            before: Some(Value::Bool(x.enabled)),
            after: Some(Value::Bool(y.enabled)),
        });
    }
    clip_change(x, y).map(ItemEdit::Change)
}

fn clips_change(track: &str, a: Clips<'_>, b: Clips<'_>, edited: &[Edited<'_>]) -> Option<Change> {
    let here = |x: &Spot<'_>| x.layer == 0 && x.track == track;
    if a.len() == b.len()
        && edited.len() > a.len() / 16
        && a.placed()
            .zip(b.placed())
            .all(|(pa, pb)| pa.no() == pb.no())
    {
        let mut changed = Vec::new();
        let mut same_ids = true;
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            if std::ptr::eq(x, y) {
                continue;
            }
            if x.id != y.id {
                same_ids = false;
                break;
            }
            if let Some(edit) = classify_clip_edit(x, y) {
                changed.push((i, y.id.as_str(), edit));
            }
        }
        if same_ids {
            return Change::of_field_edits(Vec::new(), Vec::new(), None, changed);
        }
    }
    let (pos_a, pos_b) = if edited.len() > (a.len() + b.len()) / 16 {
        let ma: HashMap<&str, usize> = a
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect();
        let mb: HashMap<&str, usize> = b
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect();
        (Some(ma), Some(mb))
    } else {
        (None, None)
    };
    let at = |row: Clips<'_>, map: &Option<HashMap<&str, usize>>, c: &Clip| match map {
        Some(m) => *m.get(c.id.as_str()).expect("a clip of the row"),
        None => row.position_of(c).expect("a clip of the row"),
    };
    let (mut removed, mut added, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    for e in edited {
        match (e.was.filter(here), e.now.filter(here)) {
            (Some(x), Some(y)) => {
                kept.push((at(a, &pos_a, x.clip), at(b, &pos_b, y.clip), x.clip, y.clip));
            }
            (Some(x), None) => removed.push((at(a, &pos_a, x.clip), x.clip)),
            (None, Some(y)) => added.push((at(b, &pos_b, y.clip), y.clip)),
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
            let edit = classify_clip_edit(x, y)?;
            Some((rank(j, &added), y.id.as_str(), edit))
        })
        .collect();
    let json = |list: Vec<(usize, &Clip)>| -> Vec<(usize, Value)> {
        list.into_iter().map(|(at, c)| (at, to_value(c))).collect()
    };
    Change::of_field_edits(json(removed), json(added), order, changed)
}

fn media_change(a: &MediaPool, b: &MediaPool) -> Option<Change> {
    if a.same(b) {
        return None;
    }
    let (a, b): (Vec<&Media>, Vec<&Media>) = (a.iter().collect(), b.iter().collect());
    changed_items(&a, &b, |m| &m.id, leaf)
}

fn changed_items<T: serde::Serialize + PartialEq>(
    a: &[&T],
    b: &[&T],
    id: impl Fn(&T) -> &str,
    each: impl Fn(&T, &T) -> Option<Change>,
) -> Option<Change> {
    Change::of_lists(
        &a.iter().map(|x| id(x)).collect::<Vec<_>>(),
        &b.iter().map(|x| id(x)).collect::<Vec<_>>(),
        |i| to_value(a[i]),
        |i| to_value(b[i]),
        |i, j| {
            let same = std::ptr::eq(a[i], b[j]) || a[i] == b[j];
            (!same).then(|| each(a[i], b[j]))?
        },
    )
}

pub(super) fn subtitle_track_change(a: &SubtitleTrack, b: &SubtitleTrack) -> Option<Change> {
    if a == b {
        return None;
    }
    let rest = leaf(&SubtitleTrackLeaf::of(a), &SubtitleTrackLeaf::of(b));
    let lists = [(
        "cues",
        diff_vec(&a.cues, &b.cues, |a, b| {
            Change::of_items(
                a,
                b,
                |c| &c.id,
                |a, b| moved_only(a, b, |c| &mut c.start, "start"),
            )
        }),
    )];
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
        if field != "start" {
            let mut c = self.0.edit(at);
            return vidcut_project::change::shift_json(&mut *c, field, by);
        }
        let Some(p) = self.0.view().placed_at(at) else {
            return Err(format!("no clip at {at}"));
        };
        if p.start.checked_add(by).is_none() {
            return Err(format!("start of {} goes out of range", self.0.id_at(at)));
        }
        self.0.slide_at(at, by);
        Ok(())
    }

    fn shift_range(
        &mut self,
        range: std::ops::RangeInclusive<usize>,
        field: &str,
        by: i64,
    ) -> std::result::Result<(), String> {
        if field != "start" {
            for i in range {
                self.shift(i, field, by)?;
            }
            return Ok(());
        }
        for (idx, p) in (range.clone()).zip(
            self.0
                .view()
                .part(*range.start()..*range.end() + 1)
                .placed(),
        ) {
            if p.start.checked_add(by).is_none() {
                return Err(format!("start of {} goes out of range", self.0.id_at(idx)));
            }
        }
        self.0.slide_range(range, by);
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
        if field == "enabled"
            && let Some(on) = target.and_then(Value::as_bool)
        {
            self.0.set_enabled(at, on);
            return Ok(());
        }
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

    fn set_field_range(
        &mut self,
        range: std::ops::RangeInclusive<usize>,
        field: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        forward: bool,
    ) -> std::result::Result<(), String> {
        let target = if forward { after } else { before };
        if field == "enabled"
            && let Some(on) = target.and_then(Value::as_bool)
        {
            self.0.set_enabled_range(range, on);
            return Ok(());
        }
        for i in range {
            self.set_field(i, field, before, after, forward)?;
        }
        Ok(())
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

pub(super) fn moved_only<T: serde::Serialize + Clone + PartialEq>(
    a: &T,
    b: &T,
    at: impl Fn(&mut T) -> &mut i64,
    field: &str,
) -> Option<Change> {
    let mut probe = a.clone();
    let was = *at(&mut probe);
    let mut b_probe = b.clone();
    let is = *at(&mut b_probe);
    if was != is {
        *at(&mut probe) = is;
        if &probe == b {
            return Some(shifted(field, was, is));
        }
    }
    leaf(a, b)
}

pub(super) fn leaf<T: serde::Serialize + PartialEq + ?Sized>(a: &T, b: &T) -> Option<Change> {
    if a == b {
        return None;
    }
    Change::between(&to_value(a), &to_value(b))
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
    let mut c = Changes::default();
    let (mut un_a, mut un_b) = (Vec::new(), Vec::new());
    for e in edited {
        match (e.was, e.now) {
            (Some(w), Some(n)) if w.clip.id == n.clip.id => {
                if (w.track, w.layer, w.clip) != (n.track, n.layer, n.clip) {
                    c.modified.push(n.clip.id.clone());
                }
            }
            (was, now) => {
                un_a.extend(was);
                un_b.extend(now);
            }
        }
    }
    let a = index(before, &skip, un_a.into_iter());
    let b = index(after, &skip, un_b.into_iter());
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
    c.created.sort_by_cached_key(key);
    c.modified.sort_by_cached_key(key);
    c.deleted.sort_by_cached_key(key);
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

    #[test]
    fn changed_read_only_matches_json_between_for_bulk_enabled_and_shift() {
        let mut before = Project::new(Settings::default());
        let tl = before.new_timeline("T".into(), String::new());
        before.add_timeline(tl);
        let clips: Vec<Clip> = (0..6)
            .map(|i| Clip {
                id: format!("c{}", i + 1),
                media: "m1".into(),
                start: i * 20,
                duration: 20,
                source_in: 0,
                video: true,
                enabled: true,
                ..Clip::default()
            })
            .collect();
        before.tracks.clips_mut(0).replace(clips);

        let mut after = before.clone();
        after.rev += 1;
        after.tracks.clips_mut(0).set_enabled_range(0..=3, false);
        after.tracks.clips_mut(0).slide_range(4..=5, 10);

        let delta = changed(&before, &after).unwrap();
        let mut reverted = after.clone();
        undo_step(&mut reverted, &delta, false).unwrap();
        assert_eq!(to_json(&reverted), to_json(&before));
        undo_step(&mut reverted, &delta, true).unwrap();
        assert_eq!(to_json(&reverted), to_json(&after));
    }
}
