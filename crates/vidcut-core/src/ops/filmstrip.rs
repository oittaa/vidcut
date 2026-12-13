use super::{Edge, gap_delta, linked};
use crate::model::TrackView;
use crate::model::{Clip, Project};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripFrame {
    pub number: i64,
    pub source: Option<i64>,
    pub inside: bool,
}

pub fn strip(
    p: &Project,
    c: &Clip,
    outgoing: bool,
    numbers: impl IntoIterator<Item = i64>,
) -> Vec<StripFrame> {
    let have = p.source_range(c);
    let zero = if outgoing { c.end() - 1 } else { c.start };
    numbers
        .into_iter()
        .map(|number| {
            let t = zero + number;
            let source = c.source_at(t);
            StripFrame {
                number,
                source: have
                    .as_ref()
                    .is_some_and(|h| h.contains(&source))
                    .then_some(source),
                inside: (c.start..c.end()).contains(&t),
            }
        })
        .collect()
}

fn room(p: &Project, c: &Clip, tail: bool) -> i64 {
    p.source_range(c)
        .map_or(i64::MAX / 4, |have| c.room(tail, have))
}

pub fn extends(p: &Project, t: TrackView<'_>, at: i64) -> (bool, bool) {
    let side = |tail: bool| {
        t.clips
            .iter()
            .find(|c| if tail { c.end() == at } else { c.start == at })
            .is_some_and(|c| room(p, c, tail) > 0)
    };
    (side(true), side(false))
}

fn side_reach(p: &Project, c: &Clip, edge: Edge, ripple: bool) -> (i64, i64) {
    match edge {
        Edge::Tail => (1 - c.duration, room(p, c, true)),
        Edge::Head => {
            let before = if ripple { i64::MAX } else { c.start };
            (-room(p, c, false).min(before), c.duration - 1)
        }
    }
}

fn least(reaches: impl Iterator<Item = (i64, i64)>) -> (i64, i64) {
    reaches
        .reduce(|a, b| (a.0.max(b.0), a.1.min(b.1)))
        .unwrap_or_default()
}

fn least_of(
    p: &Project,
    ids: &[String],
    alone: bool,
    reach: impl Fn(&Clip) -> (i64, i64),
) -> (i64, i64) {
    let ids = match alone {
        true => ids.to_vec(),
        false => linked::with_ties(p, ids),
    };
    least(ids.iter().filter_map(|id| p.clip(id)).map(reach))
}

pub fn trim_reach(
    p: &Project,
    ids: &[String],
    edge: Edge,
    alone: bool,
    ripple: bool,
) -> (i64, i64) {
    least_of(p, ids, alone, |c| side_reach(p, c, edge, ripple))
}

pub fn slip_reach(p: &Project, ids: &[String], alone: bool) -> (i64, i64) {
    least_of(p, ids, alone, |c| (-room(p, c, false), room(p, c, true)))
}

pub fn roll_reach(p: &Project, outgoing: &str, alone: bool) -> (i64, i64) {
    let mut ids = vec![outgoing.to_string()];
    if !alone {
        ids = linked::anchors(p, &ids);
    }
    let Some((ti, ci)) = p.find_clip(&ids[0]) else {
        return (0, 0);
    };
    let clips = p.tracks.at(ti).clips;
    let Some(inc) = clips.starting(clips.at(ci).end()) else {
        let (least, most) = trim_reach(p, &ids, Edge::Tail, alone, false);
        return (least, gap_delta(p, ti, ci, Edge::Tail, most, false));
    };
    ids.push(inc.id.clone());
    let tied = match alone {
        true => Vec::new(),
        false => linked::tied_to_run(p, &ids),
    };
    let rolled = |id: &String, lead: &String| {
        let edge = match *lead == ids[0] {
            true => Edge::Tail,
            false => Edge::Head,
        };
        Some(side_reach(p, p.clip(id)?, edge, false))
    };
    let ends = ids.iter().filter_map(|id| rolled(id, id));
    least(ends.chain(tied.iter().filter_map(|(id, lead)| rolled(id, lead))))
}

#[cfg(test)]
mod tests {
    use crate::test_support::Fixture;

    use super::*;

    fn two_clips() -> Fixture {
        let mut f = Fixture::new(&[(10.0, true), (4.0, true)]);
        f.append("m1", 0, 50);
        f.append("m2", 10, 60);
        f
    }

    fn clip<'a>(f: &'a Fixture, id: &str) -> &'a Clip {
        f.editor.project().clip(id).unwrap()
    }

    #[test]
    fn an_outgoing_strip_numbers_its_last_frame_zero_and_dims_the_frames_past_it() {
        let f = two_clips();
        let numbers: Vec<(i64, Option<i64>, bool)> =
            strip(f.editor.project(), clip(&f, "c1"), true, -1..=1)
                .into_iter()
                .map(|s| (s.number, s.source, s.inside))
                .collect();
        assert_eq!(
            numbers,
            [
                (-1, Some(48), true),
                (0, Some(49), true),
                (1, Some(50), false)
            ]
        );
    }

    #[test]
    fn an_incoming_strip_has_no_frame_before_its_media() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 50);
        let numbers: Vec<(i64, Option<i64>, bool)> =
            strip(f.editor.project(), clip(&f, "c1"), false, -1..=0)
                .into_iter()
                .map(|s| (s.number, s.source, s.inside))
                .collect();
        assert_eq!(numbers, [(-1, None, false), (0, Some(0), true)]);
    }

    #[test]
    fn a_cut_extends_on_the_side_whose_clip_has_media_past_it() {
        let f = two_clips();
        let p = f.editor.project();
        assert_eq!(extends(p, p.track("V1").unwrap(), 50), (true, true));
    }

    #[test]
    fn a_clip_ending_on_its_medias_last_frame_cannot_extend_its_out() {
        let mut f = Fixture::new(&[(2.0, true)]);
        f.append("m1", 0, 50);
        let p = f.editor.project();
        assert_eq!(extends(p, p.track("V1").unwrap(), 50), (false, false));
    }

    #[test]
    fn a_roll_reaches_as_far_as_both_clips_media_allow() {
        let f = two_clips();
        let p = f.editor.project();
        assert_eq!(roll_reach(p, "c1", false), (-10, 49));
    }
}
