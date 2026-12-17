use crate::lookup::linked;
use crate::model::SheetId;
use crate::model::{Clip, ClipId, Edge, Project, Timed, TrackView};
use crate::pace::ClipPlay;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripFrame {
    pub number: i64,
    pub source: Option<i64>,
    pub inside: bool,
}

pub fn strip(
    p: &Project,
    c: Timed<&Clip>,
    outgoing: bool,
    numbers: impl IntoIterator<Item = i64>,
) -> Vec<StripFrame> {
    let limit = p.source_limit_at(&c, p.fps());
    let play = ClipPlay::of(p, &c);
    let still = p.clip_media(&c).is_some_and(|m| m.is_still());
    let zero = if outgoing { c.end() - 1 } else { c.start };
    numbers
        .into_iter()
        .map(|number| {
            let t = zero + number;
            let k = t - c.start;
            let source = c.source_at(t);
            let fits = limit.is_some_and(|(_, lim)| still || play.frame_overlaps(k, lim));
            StripFrame {
                number,
                source: fits.then_some(source),
                inside: (c.start..c.end()).contains(&t),
            }
        })
        .collect()
}

fn room(p: &Project, c: &Clip, tail: bool) -> i64 {
    p.clip_room(c, tail, p.fps()).unwrap_or(i64::MAX / 4)
}

pub fn extends(p: &Project, t: TrackView<'_>, at: i64) -> (bool, bool) {
    let side = |tail: bool| {
        t.clips
            .iter()
            .find(|c| if tail { c.end() == at } else { c.start == at })
            .is_some_and(|c| room(p, &c, tail) > 0)
    };
    (side(true), side(false))
}

pub fn side_reach(p: &Project, c: Timed<&Clip>, edge: Edge, ripple: bool) -> (i64, i64) {
    match edge {
        Edge::Tail => (1 - c.duration, room(p, &c, true)),
        Edge::Head => {
            let before = if ripple { i64::MAX } else { c.start };
            (-room(p, &c, false).min(before), c.duration - 1)
        }
    }
}

pub fn least(reaches: impl Iterator<Item = (i64, i64)>) -> (i64, i64) {
    reaches
        .reduce(|a, b| (a.0.max(b.0), a.1.min(b.1)))
        .unwrap_or_default()
}

fn least_of(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    alone: bool,
    reach: impl Fn(Timed<&Clip>) -> (i64, i64),
) -> (i64, i64) {
    let ids = match alone {
        true => ids.to_vec(),
        false => linked::with_ties(p, sheet_id, ids),
    };
    least(
        ids.into_iter()
            .filter_map(|id| p.clip(sheet_id, id))
            .map(reach),
    )
}

pub fn trim_reach(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    edge: Edge,
    alone: bool,
    ripple: bool,
) -> (i64, i64) {
    least_of(p, sheet_id, ids, alone, |c| side_reach(p, c, edge, ripple))
}

pub fn slip_reach(p: &Project, sheet_id: &SheetId, ids: &[ClipId], alone: bool) -> (i64, i64) {
    least_of(p, sheet_id, ids, alone, |c| {
        (-room(p, &c, false), room(p, &c, true))
    })
}
