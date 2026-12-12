use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    Edge, check_source, clear_range, edit_near, follow, gap_after, layers, linked, locate,
    main_index, place, ripples, split_at, subtitles, trim,
};
use crate::error::Result;
use crate::model::{Clip, Project};

struct Tail {
    id: String,
    by: i64,
    gap: i64,
}

struct Grown {
    id: String,
    by: i64,
}

fn longer(p: &Project, (ti, ci): (usize, usize), by: i64) -> Result<i64> {
    let mut c = p.tracks.at(ti).clips[ci].clone();
    c.duration += by;
    check_source(p, &c)?;
    Ok(c.duration)
}

fn grow(p: &mut Project, grown: Vec<Grown>) {
    for Grown { id, by } in grown {
        if let Some((ti, ci)) = p.find_clip(&id) {
            let mut c = p.tracks.clips_mut(ti).remove(ci);
            c.duration += by;
            clear_range(p, ti, c.start, c.end());
            place(p, ti, c);
        }
    }
}

fn share_track(p: &Project, id: &str) -> bool {
    let mut tracks = HashSet::new();
    let ids = std::iter::once(id.to_string()).chain(p.tied(id));
    !(ids.filter_map(|x| p.find_clip(&x))).all(|(ti, _)| tracks.insert(ti))
}

pub(super) fn trim_tails(
    p: &mut Project,
    ids: Vec<String>,
    ripple: Option<bool>,
    mut size: impl FnMut(&mut Project, &str) -> Result<Option<(i64, i64)>>,
) -> Result<()> {
    let mut sized = |p: &mut Project, ids: Vec<String>| -> Result<Vec<Tail>> {
        let mut tails = Vec::new();
        for id in ids {
            match size(p, &id)? {
                None | Some((0, 0)) => {}
                Some((by, gap)) => tails.push(Tail { id, by, gap }),
            }
        }
        Ok(tails)
    };
    let (mut free, mut below, mut held) = (Vec::new(), Vec::new(), ids);
    if !held.iter().any(|id| share_track(p, id)) {
        let main = main_index(p);
        let moves_on = |id: &String| {
            let at = p.find_clip(id);
            at.is_some_and(|(ti, ci)| ripples(p, ti, p.tracks.at(ti).clips.at(ci).start, ripple))
        };
        let on_main = |id: &String| p.find_clip(id).is_some_and(|(ti, _)| ti == main);
        (free, held) = held.into_iter().partition(moves_on);
        (below, free) = free.into_iter().partition(on_main);
    }
    let free = sized(p, free)?;
    trim_free(p, free, ripple)?;
    let below = sized(p, below)?;
    if !below.is_empty() {
        trim_main(p, main_index(p), below)?;
    }
    for id in held {
        for Tail { id, by, gap } in sized(p, vec![id])? {
            if by != 0 {
                trim(p, &id, Edge::Tail, by, ripple)?;
            }
            if gap > 0 {
                gap_after(p, &id, gap, ripple)?;
            }
        }
    }
    Ok(())
}

fn trim_main(p: &mut Project, main: usize, tails: Vec<Tail>) -> Result<()> {
    let before = follow::Before::of(p);
    let mut moves = Vec::new();
    let mut grown = Vec::new();
    for Tail { id, by, gap } in &tails {
        let (ti, ci) = locate(p, id)?;
        moves.push((p.tracks.at(ti).clips[ci].end(), by + gap));
        let duration = longer(p, (ti, ci), *by)?;
        for (other, _) in linked::tied_to(p, id) {
            let (oti, oci) = locate(p, &other)?;
            let duration = longer(p, (oti, oci), *by)?;
            match *by > 0 {
                true => grown.push(Grown { id: other, by: *by }),
                false => p.tracks.clip_mut(oti, oci).duration = duration,
            }
        }
        p.tracks.clip_mut(ti, ci).duration = duration;
    }
    moves.sort_unstable();
    p.tracks.clips_mut(main).shift_after(&moves);
    let trimmed: Vec<String> = tails.into_iter().map(|t| t.id).collect();
    follow::follow(
        p,
        &before,
        &follow::Edit {
            trimmed: &trimmed,
            ..Default::default()
        },
    );
    grow(p, grown);
    Ok(())
}

fn trim_free(p: &mut Project, tails: Vec<Tail>, ripple: Option<bool>) -> Result<()> {
    type Moves = BTreeMap<usize, Vec<(i64, i64)>>;
    let (mut trims, mut gaps, mut moves) = (Moves::new(), Moves::new(), Moves::new());
    let mut grown = Vec::new();
    for Tail { id, by, gap } in tails {
        let (ti, ci) = locate(p, &id)?;
        let end = p.tracks.at(ti).clips[ci].end();
        trims.entry(ti).or_default().push((end, by));
        gaps.entry(ti).or_default().push((end, gap));
        moves.entry(ti).or_default().push((end, by + gap));
        let duration = longer(p, (ti, ci), by)?;
        for (other, _) in linked::tied_to(p, &id) {
            let (oti, oci) = locate(p, &other)?;
            let (from, end) = {
                let c = p.tracks.at(oti).clips.at(oci);
                (c.start, c.end())
            };
            let duration = longer(p, (oti, oci), by)?;
            let moves_on = ripples(p, oti, from, ripple);
            if moves_on {
                trims.entry(oti).or_default().push((end, by));
                moves.entry(oti).or_default().push((end, by));
            }
            match by > 0 && !moves_on {
                true => grown.push(Grown { id: other, by }),
                false => p.tracks.clip_mut(oti, oci).duration = duration,
            }
        }
        p.tracks.clip_mut(ti, ci).duration = duration;
    }
    for (ti, mut moves) in moves {
        let listed = |all: &mut Moves| {
            let mut list = all.remove(&ti).unwrap_or_default();
            list.sort_unstable();
            list
        };
        moves.sort_unstable();
        p.tracks.clips_mut(ti).shift_after(&moves);
        layers::shift_after(p, ti, &listed(&mut trims), &listed(&mut gaps))?;
    }
    grow(p, grown);
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct Moved {
    at: i64,
    by: i64,
    sum: i64,
}

fn push(moves: &mut Vec<Moved>, at: i64, by: i64) {
    let sum = by + moves.last().map_or(0, |m| m.sum);
    moves.push(Moved { at, by, sum });
}

fn shift(moves: &[Moved], t: i64) -> i64 {
    let first = moves.partition_point(|m| m.at > t);
    let before = first.checked_sub(1).map_or(0, |k| moves[k].sum);
    moves.last().map_or(0, |m| m.sum) - before
}

fn taken_place(moves: &[Moved], until: Option<i64>, at: i64) -> Option<i64> {
    if until.is_none_or(|until| at <= until) {
        return Some(at);
    }
    let last = moves.last()?.at;
    (last + shift(moves, last) == at).then_some(last)
}

#[derive(Debug, Default)]
pub(super) struct Later {
    rows: BTreeMap<usize, Vec<Moved>>,
    cues: Vec<Moved>,
    cuts: subtitles::Cuts,
    until: Option<i64>,
    next: Option<i64>,
}

impl Later {
    pub fn shift(&self, ti: usize, t: i64) -> i64 {
        self.rows.get(&ti).map_or(0, |moves| shift(moves, t))
    }

    fn place(&mut self, p: &mut Project, ti: usize, at: i64) -> i64 {
        let moves = self.rows.get(&ti).map_or(&[][..], Vec::as_slice);
        taken_place(moves, self.until, at).unwrap_or_else(|| {
            self.settle(p);
            at
        })
    }

    fn moves(&mut self, at: i64, by: i64) {
        let free = if by < 0 { at + by } else { at - 1 };
        self.next = Some(self.next.map_or(free, |next| next.min(free)));
    }

    fn row(&mut self, ti: usize, (at, row): (i64, i64), by: i64) {
        push(self.rows.entry(ti).or_default(), row, by);
        self.moves(at, by);
    }

    fn cues(&mut self, p: &mut Project, at: i64, by: i64) {
        let row = taken_place(&self.cues, self.until, at).unwrap_or_else(|| {
            self.settle(p);
            at
        });
        match by < 0 {
            true => self.cuts.cut(p, (at + by, row)),
            false => self.cuts.split(p, row),
        }
        push(&mut self.cues, row, by);
        self.moves(at, by);
    }

    fn step(&mut self) {
        let next = self.until.into_iter().chain(self.next.take()).min();
        self.until = next;
    }

    fn reach(&mut self, p: &mut Project, ids: &[String]) {
        let Some(until) = self.until else {
            return;
        };
        let near = |id: &String| p.clip(id).is_none_or(|c| c.end() <= until);
        if !linked::with_ties(p, ids).iter().all(near) {
            self.settle(p);
        }
    }

    pub fn settle(&mut self, p: &mut Project) {
        let Self {
            rows, cues, cuts, ..
        } = std::mem::take(self);
        for (ti, moves) in rows {
            let moves: Vec<(i64, i64)> = moves.iter().rev().map(|m| (m.at, m.by)).collect();
            p.tracks.clips_mut(ti).shift_after(&moves);
        }
        if !cues.is_empty() {
            cuts.settle(p);
            subtitles::shifted(p, |x| x + shift(&cues, x));
        }
    }
}

struct Away {
    track: String,
    clip: Clip,
    by: i64,
}

pub(super) fn tails_across(
    p: &mut Project,
    moves: &[(String, i64)],
    later: &mut Later,
) -> Result<()> {
    let ids: Vec<String> = moves.iter().map(|(id, _)| id.clone()).collect();
    later.reach(p, &ids);
    let mut active: Vec<(usize, &String, i64)> = moves
        .iter()
        .filter(|(_, by)| *by != 0)
        .map(|(id, by)| Ok((locate(p, id)?.0, id, *by)))
        .collect::<Result<_>>()?;
    if active.is_empty() {
        return Ok(());
    }
    active.sort_by_key(|(ti, ..)| *ti);
    let sync_by = active[0].2;
    let mut own: HashMap<&str, i64> = HashMap::new();
    for (id, by) in moves {
        own.entry(id.as_str()).or_insert(*by);
    }
    let of = |id: &str, by: i64| own.get(id).copied().unwrap_or(by);
    let mut away: Vec<Away> = Vec::new();
    let mut ends: HashMap<String, i64> = HashMap::new();
    for &(_, id, by) in &active {
        if ends.contains_key(id) {
            continue;
        }
        let parts = linked::parts(p, std::slice::from_ref(id));
        let lead = parts.leads.first().unwrap_or(id).clone();
        let (ti, ci) = locate(p, &lead)?;
        let clip = p.tracks.clips_mut(ti).remove(ci);
        let track = p.tracks.at(ti).id.clone();
        let by_lead = of(&lead, by);
        ends.insert(lead, clip.end());
        away.push(Away {
            track,
            clip,
            by: by_lead,
        });
        for t in linked::take(p, &parts.rest)? {
            ends.insert(t.clip.id.clone(), t.clip.end());
            away.push(Away {
                track: t.track,
                by: of(&t.clip.id, by),
                clip: t.clip,
            });
        }
    }
    let Some(&first) = ends.get(active[0].1) else {
        return Ok(());
    };
    let least = (-sync_by).max(0);
    let mut edits: HashMap<usize, (i64, i64)> = HashMap::new();
    for ti in 0..p.tracks.len() {
        let t = p.tracks.at(ti);
        let home = away.iter().find(|a| a.track == t.id);
        if t.locked || (home.is_none() && !t.sync_lock) {
            continue;
        }
        let (at, by) = match home {
            Some(a) => (a.clip.end(), a.by),
            None => (
                edit_near(p, ti, first, least, later).unwrap_or(first),
                sync_by,
            ),
        };
        edits.insert(ti, (at, by));
        let row = later.place(p, ti, at);
        if by < 0 {
            clear_range(p, ti, at + by, row);
        } else if by > 0 {
            split_at(p, ti, row);
        }
        if by != 0 {
            if home.is_some() {
                layers::spanning(p, ti, at, at, by)?;
            }
            layers::shift(p, ti, at, by);
            later.row(ti, (at, row), by);
        }
    }
    later.cues(p, first, sync_by);
    for Away {
        track,
        mut clip,
        by,
    } in away
    {
        let end = clip.end();
        clip.duration += by;
        check_source(p, &clip)?;
        let ti = p.track_index(&track).expect("tracks stay");
        if edits.get(&ti) == Some(&(end, by)) {
            place(p, ti, clip);
        } else {
            later.settle(p);
            linked::put(p, &track, clip)?;
        }
    }
    later.step();
    Ok(())
}

pub(super) fn gaps_across(
    p: &mut Project,
    gaps: &[(String, i64)],
    later: &mut Later,
) -> Result<()> {
    let mut active: Vec<(usize, &String, i64)> = gaps
        .iter()
        .filter(|(_, frames)| *frames > 0)
        .map(|(id, frames)| Ok((locate(p, id)?.0, id, *frames)))
        .collect::<Result<_>>()?;
    if active.is_empty() {
        return Ok(());
    }
    active.sort_by_key(|(ti, ..)| *ti);
    let sync_frames = active[0].2;
    let mut first = None;
    let mut homes: BTreeMap<usize, (i64, i64)> = BTreeMap::new();
    for (_, id, frames) in active {
        let parts = linked::parts(p, std::slice::from_ref(id));
        let lead = parts.leads.first().unwrap_or(id);
        for id in std::iter::once(lead).chain(parts.rest.iter().map(|(id, _)| id)) {
            let (ti, ci) = locate(p, id)?;
            let end = p.tracks.at(ti).clips[ci].end();
            first.get_or_insert(end);
            homes.entry(ti).or_insert((end, frames));
        }
    }
    let Some(first) = first else {
        return Ok(());
    };
    for ti in 0..p.tracks.len() {
        let t = p.tracks.at(ti);
        let home = homes.get(&ti).copied();
        if t.locked || (home.is_none() && !t.sync_lock) {
            continue;
        }
        let (at, frames) = home.unwrap_or_else(|| {
            let near = edit_near(p, ti, first, 0, later);
            (near.unwrap_or(first), sync_frames)
        });
        let row = later.place(p, ti, at);
        match home.is_some() {
            true => layers::spanning(p, ti, at, at, frames)?,
            false => drop(split_at(p, ti, row)),
        }
        layers::shift(p, ti, at, frames);
        later.row(ti, (at, row), frames);
    }
    later.cues(p, first, sync_frames);
    later.step();
    Ok(())
}
