use super::geometry::{Hit, Rows, Scale};
use super::gesture::Gesture;
use eframe::egui::Pos2;
use std::sync::Arc;
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, Project, TrackView};

use super::{geometry, track_of_clip};
use vidcut_project::lookup;
use vidcut_project::model::Edge;

pub(crate) use crate::controls::edit_sel::{EditSel, Side};

fn to_sel(pt: lookup::linked::EditPoint) -> EditSel {
    let side = match pt.side {
        lookup::linked::EditSide::Out => Side::Out,
        lookup::linked::EditSide::In => Side::In,
        lookup::linked::EditSide::Both => Side::Both,
    };
    EditSel {
        at: pt.at,
        side,
        track: pt.track,
    }
}

fn to_point(e: &EditSel) -> lookup::linked::EditPoint {
    let side = match e.side {
        Side::Out => lookup::linked::EditSide::Out,
        Side::In => lookup::linked::EditSide::In,
        Side::Both | Side::Audio => lookup::linked::EditSide::Both,
    };
    lookup::linked::EditPoint {
        at: e.at,
        side,
        track: e.track,
    }
}

pub(crate) fn edit_points_on(p: &Project, sheet_id: &SheetId, auto_select: bool) -> Vec<i64> {
    lookup::linked::edit_points_on(p, sheet_id, auto_select)
}

pub(crate) fn edit_at_on(
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    auto_select: bool,
) -> Option<EditSel> {
    lookup::linked::edit_at_on(p, sheet_id, at, auto_select).map(to_sel)
}

pub(super) fn nearest_edit_on(
    p: &Project,
    sheet_id: &SheetId,
    now: i64,
    auto_select: bool,
) -> Option<(i64, EditSel)> {
    lookup::linked::nearest_edit_on(p, sheet_id, now, auto_select).map(|(at, pt)| (at, to_sel(pt)))
}

pub(super) fn gap_at(t: TrackView<'_>, f: i64) -> Option<(i64, i64)> {
    lookup::gap_at(t, f)
}

pub(super) const GAP_EDGE: f32 = 10.0;

pub(super) fn gap_grab(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
) -> Option<Gesture> {
    let row = rows.at(pos.y)?;
    let t = p.tracks(sheet_id).by_id(row.track.track()?)?;
    let (a, b) = gap_at(t, scale.frame(pos.x).floor() as i64)?;
    let near = |x: i64| (pos.x - scale.xf(x)).abs() <= GAP_EDGE;
    let edge = match (near(a), near(b)) {
        (_, true) => Edge::Tail,
        (true, false) => Edge::Head,
        (false, false) => return None,
    };
    Some(Gesture::GapTrim {
        track: t.id,
        gap: (a, b),
        edge,
    })
}

pub(super) fn gap_side(p: &Project, sheet_id: &SheetId, e: &EditSel) -> Option<(ClipId, Edge)> {
    let t = p.tracks(sheet_id).by_id(e.track)?;
    let (clip, edge, inside) = match (e.side, t.clips.ending(e.at), t.clips.starting(e.at)) {
        (Side::Out, None, Some(next)) => (next.id, Edge::Tail, e.at - 1),
        (Side::In, Some(last), None) => (last.id, Edge::Head, e.at),
        _ => return None,
    };
    let (a, b) = gap_at(t, inside)?;
    let at = if edge == Edge::Head { a } else { b };
    (a < b && at == e.at).then_some((clip, edge))
}

pub(super) fn linked_gaps(p: &Project, sheet_id: &SheetId, e: &EditSel) -> Vec<EditSel> {
    let Some((clip, _)) = gap_side(p, sheet_id, e) else {
        return Vec::new();
    };
    (p.tied(sheet_id, clip).into_iter())
        .filter_map(|id| track_of_clip(p, sheet_id, id))
        .map(|track| EditSel { track, ..*e })
        .filter(|x| x.track != e.track && gap_side(p, sheet_id, x).is_some())
        .filter(|x| (p.tracks(sheet_id).by_id(x.track)).is_some_and(|t| !t.locked))
        .collect()
}

pub(super) fn ripples(p: &Project, sheet_id: &SheetId, clip: ClipId) -> bool {
    lookup::linked::ripples(p, sheet_id, clip)
}

pub(super) fn blade_at(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    scale: &Scale,
    x: f32,
    playhead: Option<i64>,
) -> Option<i64> {
    let under = scale.under(x);
    let at = playhead
        .filter(|&h| ((h - under) as f64 * scale.ppf).abs() <= f64::from(geometry::SNAP_PX))
        .unwrap_or(under);
    p.clip(sheet_id, id)
        .filter(|c| c.start < at && at < c.end())
        .map(|_| at)
}

pub(super) fn linked_edits(p: &Project, sheet_id: &SheetId, found: Vec<EditSel>) -> Vec<EditSel> {
    let mut out = found.clone();
    let points: Vec<lookup::linked::EditPoint> = found.iter().map(to_point).collect();
    for pt in lookup::linked::linked_edits(p, sheet_id, &points) {
        let s = to_sel(pt);
        if !out.iter().any(|y| y.same(&s)) {
            out.push(s);
        }
    }
    out
}

pub(super) fn hit_edit(p: &Project, sheet_id: &SheetId, what: &Hit) -> Option<EditSel> {
    let (id, at, side) = match *what {
        Hit::Edge(id, Edge::Head) => (id, p.clip(sheet_id, id)?.start, Side::In),
        Hit::Edge(id, Edge::Tail) => (id, p.clip(sheet_id, id)?.end(), Side::Out),
        Hit::Roll { outgoing, .. } => (outgoing, p.clip(sheet_id, outgoing)?.end(), Side::Both),
        Hit::AudioEdit { clip, edge } => (clip, audio_edge(p, sheet_id, clip, edge)?, Side::Audio),
        _ => return None,
    };
    let track = track_of_clip(p, sheet_id, id)?;
    Some(EditSel { at, side, track })
}

pub(super) fn hit_gap(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
) -> Option<EditSel> {
    let Gesture::GapTrim { track, gap, edge } = gap_grab(p, sheet_id, rows, scale, pos)? else {
        return None;
    };
    let (at, side) = match edge {
        Edge::Head => (gap.0, Side::In),
        Edge::Tail => (gap.1, Side::Out),
    };
    Some(EditSel { at, side, track }).filter(|e| gap_side(p, sheet_id, e).is_some())
}

pub(crate) use crate::controls::video::repaint_in;

pub(super) fn audio_edge(p: &Project, sheet_id: &SheetId, id: ClipId, edge: Edge) -> Option<i64> {
    let c = p.clip(sheet_id, id)?;
    let s = if geometry::sounds(&c) {
        c
    } else {
        geometry::sound_of(p, sheet_id, &c)?.1
    };
    Some(if edge == Edge::Tail { s.end() } else { s.start })
}

pub(super) use vidcut_project::lookup::linked::audio_edit_at;

#[derive(Debug)]
pub(super) struct SentTrim {
    pub(super) until: u64,
    pub(super) project: Arc<Project>,
    pub(super) since: std::time::Instant,
}

pub(super) fn edit_exists(p: &Project, sheet_id: &SheetId, e: &EditSel) -> bool {
    vidcut_project::lookup::linked::edit_exists(p, sheet_id, e.track, e.at, e.side == Side::Audio)
}

pub(crate) use vidcut_project::lookup::linked::audio_at_cut;
pub(super) use vidcut_project::lookup::linked::{audio_edits, audio_points};

pub(super) fn nearest_edit(t: TrackView<'_>, near: i64, side: Side) -> Option<i64> {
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

pub(super) const ZOOM: std::ops::RangeInclusive<f64> = 0.01..=40.0;
pub(super) const WHEEL_ZOOM_POINTS: f32 = 200.0;
pub(super) const BORING_SECS: std::ops::RangeInclusive<f64> = 1.0..=300.0;
pub(super) const JUMP_FRAMES: std::ops::RangeInclusive<i64> = 1..=120;

impl From<vidcut_commands::TrimSide> for Side {
    fn from(s: vidcut_commands::TrimSide) -> Self {
        use vidcut_commands::TrimSide;
        match s {
            TrimSide::Out => Self::Out,
            TrimSide::In => Self::In,
            TrimSide::Both => Self::Both,
            TrimSide::Audio => Self::Audio,
        }
    }
}

impl From<Side> for vidcut_commands::TrimSide {
    fn from(s: Side) -> Self {
        match s {
            Side::Out => Self::Out,
            Side::In => Self::In,
            Side::Both => Self::Both,
            Side::Audio => Self::Audio,
        }
    }
}
