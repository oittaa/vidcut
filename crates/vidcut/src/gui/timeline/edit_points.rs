use super::geometry::Hit;
use super::geometry::Rows;
use super::geometry::Scale;
use super::gesture::Gesture;
use eframe::egui;
use eframe::egui::Pos2;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use vidcut_core::model::Clip;
use vidcut_core::model::Project;
use vidcut_core::model::Track;
use vidcut_core::model::TrackKind;
use vidcut_core::ops::Edge;
use vidcut_core::ops::MAIN;

use super::TrackRef;
use super::geometry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Out,
    In,
    Both,
    Audio,
}

pub(crate) fn edit_points_on(p: &Project, auto_select: bool) -> Vec<i64> {
    let mut v: Vec<i64> = p
        .tracks
        .iter()
        .filter(|t| !auto_select || t.auto_select)
        .flat_map(Track::edit_points)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn edit_at_on(p: &Project, at: i64, auto_select: bool) -> Option<EditSel> {
    [TrackKind::Video, TrackKind::Audio]
        .into_iter()
        .find_map(|kind| {
            let mut rows = p.tracks_of(kind);
            rows.sort_by_key(|&i| p.tracks[i].number());
            rows.into_iter().find_map(|i| {
                let t = &p.tracks[i];
                if auto_select && !t.auto_select {
                    return None;
                }
                let ends = t.clips.iter().any(|c| c.end() == at);
                let starts = t.clips.iter().any(|c| c.start == at);
                let side = match (ends, starts) {
                    (true, true) => Side::Both,
                    (false, true) => Side::In,
                    (true, false) => Side::Out,
                    (false, false) => return None,
                };
                Some(EditSel {
                    at,
                    side,
                    track: TrackRef::of(&t.id)?,
                })
            })
        })
}

pub(crate) fn nearest_edit_on(p: &Project, now: i64, auto_select: bool) -> Option<(i64, EditSel)> {
    let candidates: Vec<(i64, EditSel)> = edit_points_on(p, auto_select)
        .into_iter()
        .filter_map(|at| edit_at_on(p, at, auto_select).map(|sel| (at, sel)))
        .collect();
    if candidates.is_empty() && !auto_select {
        return Some((
            0,
            EditSel {
                at: 0,
                side: Side::Both,
                track: TrackRef::MAIN,
            },
        ));
    }
    candidates
        .into_iter()
        .min_by_key(|&(at, _)| ((at - now).abs(), at))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditSel {
    pub at: i64,
    pub side: Side,
    pub track: TrackRef,
}

impl EditSel {
    pub fn same(&self, other: &Self) -> bool {
        self.track == other.track
            && self.at == other.at
            && (self.side == Side::Audio) == (other.side == Side::Audio)
    }
}

pub(crate) fn gap_at(t: &Track, f: i64) -> Option<(i64, i64)> {
    vidcut_core::ops::gap_at(t, f)
}

pub(super) const GAP_EDGE: f32 = 10.0;

pub(super) fn gap_grab(p: &Project, rows: &Rows, scale: &Scale, pos: Pos2) -> Option<Gesture> {
    let row = rows.at(pos.y)?;
    let t = p.track(&row.track)?;
    let (a, b) = gap_at(t, scale.frame(pos.x).floor() as i64)?;
    let near = |x: i64| (pos.x - scale.xf(x)).abs() <= GAP_EDGE;
    let edge = match (near(a), near(b)) {
        (_, true) => Edge::Tail,
        (true, false) => Edge::Head,
        (false, false) => return None,
    };
    Some(Gesture::GapTrim {
        track: t.id.clone(),
        gap: (a, b),
        edge,
    })
}

pub(crate) fn ripples(p: &Project, clip: &str) -> bool {
    p.find_clip(clip).is_some_and(|(ti, ci)| {
        let start = p.tracks[ti].clips[ci].start;
        p.tracks[ti].id == MAIN
            || p.track(MAIN)
                .is_none_or(|v1| v1.clips.iter().all(|x| x.end() <= start))
    })
}

pub(super) fn blade_at(
    p: &Project,
    id: &str,
    scale: &Scale,
    x: f32,
    playhead: Option<i64>,
) -> Option<i64> {
    let under = scale.under(x);
    let at = playhead
        .filter(|&h| ((h - under) as f64 * scale.ppf).abs() <= f64::from(geometry::SNAP_PX))
        .unwrap_or(under);
    p.clip(id)
        .filter(|c| c.start < at && at < c.end())
        .map(|_| at)
}

pub(super) fn linked_edits(p: &Project, found: Vec<EditSel>) -> Vec<EditSel> {
    let mut out = found.clone();
    for e in &found {
        let Some(t) = p.track(&e.track.id()) else {
            continue;
        };
        for c in t
            .clips
            .iter()
            .filter(|c| c.start == e.at || c.end() == e.at)
        {
            let head = c.start == e.at;
            for id in p.tied(&c.id) {
                let (Some(x), Some(track)) = (p.clip(&id), TrackRef::of_clip(p, &id)) else {
                    continue;
                };
                let at = if head { x.start } else { x.end() };
                let s = EditSel {
                    at,
                    side: Side::Both,
                    track,
                };
                if !out.iter().any(|y| y.same(&s)) {
                    out.push(s);
                }
            }
        }
    }
    out
}

pub(super) fn hit_edit(p: &Project, what: &Hit) -> Option<EditSel> {
    let (id, at, side) = match what {
        Hit::Edge(id, Edge::Head) => (id, p.clip(id)?.start, Side::In),
        Hit::Edge(id, Edge::Tail) => (id, p.clip(id)?.end(), Side::Out),
        Hit::Roll { outgoing, .. } => (outgoing, p.clip(outgoing)?.end(), Side::Both),
        Hit::AudioEdit { clip, edge } => (clip, audio_edge(p, clip, *edge)?, Side::Audio),
        _ => return None,
    };
    let track = TrackRef::of_clip(p, id)?;
    Some(EditSel { at, side, track })
}

pub(crate) fn repaint_in(ctx: &egui::Context, wait: Duration) {
    ctx.request_repaint_after(wait);
}

pub(crate) fn audio_edge(p: &Project, id: &str, edge: Edge) -> Option<i64> {
    let c = p.clip(id)?;
    let s = if geometry::sounds(c) {
        c
    } else {
        let link = c.link?;
        p.tracks_of(TrackKind::Audio)
            .into_iter()
            .map(|i| &p.tracks[i])
            .flat_map(|t| {
                t.clips
                    .iter()
                    .filter(move |x| x.link == Some(link))
                    .map(move |x| (t.number(), x))
            })
            .min_by_key(|&(n, _)| std::cmp::Reverse(n))?
            .1
    };
    Some(if edge == Edge::Tail { s.end() } else { s.start })
}

pub(crate) fn audio_edit_at(p: &Project, t: &Track, at: i64) -> Option<(String, Edge)> {
    let edges: Vec<(&Clip, i64, i64)> = if t.kind == TrackKind::Video {
        geometry::band(p, t)
            .into_iter()
            .map(|b| (b.picture, b.sound.start, b.sound.end()))
            .collect()
    } else {
        t.clips
            .iter()
            .filter(|c| geometry::sounds(c))
            .map(|c| (c, c.start, c.end()))
            .collect()
    };
    [Edge::Tail, Edge::Head].into_iter().find_map(|edge| {
        edges
            .iter()
            .find(|&&(_, head, tail)| at == if edge == Edge::Tail { tail } else { head })
            .map(|(c, ..)| (c.id.clone(), edge))
    })
}

#[derive(Debug)]
pub struct SentTrim {
    pub(super) until: u64,
    pub(super) project: Arc<Project>,
    pub(super) since: std::time::Instant,
}

pub(crate) fn edit_exists(p: &Project, e: &EditSel) -> bool {
    let Some(t) = p.track(&e.track.id()) else {
        return false;
    };
    match e.side {
        Side::Audio => audio_edit_at(p, t, e.at).is_some(),
        _ => t.clips.iter().any(|c| c.start == e.at || c.end() == e.at),
    }
}

pub(crate) fn audio_at_cut(p: &Project, t: &Track, picture: i64) -> i64 {
    audio_points(p, t)
        .into_iter()
        .find(|&(cut, _)| cut == picture)
        .map_or(picture, |(_, at)| at)
}

pub(crate) fn audio_points(p: &Project, t: &Track) -> Vec<(i64, i64)> {
    if t.kind == TrackKind::Video {
        return geometry::band(p, t)
            .iter()
            .flat_map(|b| {
                [
                    (b.picture.start, b.sound.start),
                    (b.picture.end(), b.sound.end()),
                ]
            })
            .collect();
    }
    audio_edits(t).collect()
}

pub(super) fn audio_edits(t: &Track) -> impl Iterator<Item = (i64, i64)> + '_ {
    t.clips
        .iter()
        .filter(|c| geometry::sounds(c))
        .flat_map(|c| [(c.start, c.start), (c.end(), c.end())])
}

pub(crate) fn nearest_edit(t: &Track, near: i64, side: Side) -> Option<i64> {
    let points: Vec<(i64, i64)> = match side {
        Side::Out => t.clips.iter().map(|c| (c.end(), c.end())).collect(),
        Side::In => t.clips.iter().map(|c| (c.start, c.start)).collect(),
        Side::Both => t.edit_points().into_iter().map(|e| (e, e)).collect(),
        Side::Audio => audio_edits(t).collect(),
    };
    closest_cut(points, near)
}

pub(super) fn closest_cut(points: Vec<(i64, i64)>, near: i64) -> Option<i64> {
    points
        .into_iter()
        .min_by_key(|&(cut, _)| ((cut - near).abs(), cut))
        .map(|(_, at)| at)
}

pub const ZOOM: std::ops::RangeInclusive<f64> = 0.01..=40.0;
pub(super) const WHEEL_ZOOM_POINTS: f32 = 200.0;
pub const BORING_SECS: std::ops::RangeInclusive<f64> = 1.0..=300.0;
pub const JUMP_FRAMES: std::ops::RangeInclusive<i64> = 1..=120;

impl From<vidcut_core::request::TrimSide> for Side {
    fn from(s: vidcut_core::request::TrimSide) -> Self {
        use vidcut_core::request::TrimSide;
        match s {
            TrimSide::Out => Self::Out,
            TrimSide::In => Self::In,
            TrimSide::Both => Self::Both,
            TrimSide::Audio => Self::Audio,
        }
    }
}

impl From<Side> for vidcut_core::request::TrimSide {
    fn from(s: Side) -> Self {
        match s {
            Side::Out => Self::Out,
            Side::In => Self::In,
            Side::Both => Self::Both,
            Side::Audio => Self::Audio,
        }
    }
}
