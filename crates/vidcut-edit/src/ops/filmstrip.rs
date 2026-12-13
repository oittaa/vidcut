use super::{gap_delta, linked};
use vidcut_project::lookup::filmstrip::{least, side_reach, trim_reach};
use vidcut_project::model::{Edge, Project};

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
