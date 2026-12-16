use std::collections::{BTreeMap, HashMap, HashSet};
use vidcut_project::model::SheetId;

use super::linked::Taken;
use super::repace::in_media;
use super::{
    clear_range, edit_near, follow, gap_after, layers, linked, place, ripples, split_at, subtitles,
    trim_group_from,
};
use vidcut_project::error::Result;
use vidcut_project::lookup;
use vidcut_project::lookup::{check_trimmed, locate, main_index};
use vidcut_project::model::{Clip, ClipId, Edge, Project, Timed};

pub(super) struct Tail {
    pub id: ClipId,
    pub by: i64,
    pub gap: i64,
    pub own: Vec<Timed>,
    pub was: Option<Clip>,
}

impl Tail {
    pub(crate) fn new(p: &Project, sheet_id: &SheetId, id: ClipId, by: i64, gap: i64) -> Self {
        let mut own = Vec::new();
        for id in p.tied(sheet_id, id) {
            if let Some(c) = p.clip(sheet_id, id).filter(|_| by > 0) {
                let mut form = c.cloned();
                form.duration += by;
                form = in_media(p, &c, form, "at this length").unwrap_or_else(|_| c.cloned());
                own.extend((form.duration < c.duration + by).then_some(form));
            }
        }
        Self {
            id,
            by,
            gap,
            own,
            was: None,
        }
    }
}

struct Grown {
    id: ClipId,
    by: i64,
}

fn longer(
    p: &Project,
    sheet_id: &SheetId,
    (ti, ci): (usize, usize),
    by: i64,
    was_orig: Option<&Clip>,
) -> Result<i64> {
    let was = p.tracks(sheet_id).at(ti).clips.at(ci);
    let mut c = was.cloned();
    c.duration += by;
    check_trimmed(p, was_orig.unwrap_or(was.clip), &c)?;
    Ok(c.duration)
}

fn grow(p: &mut Project, sheet_id: &SheetId, grown: Vec<Grown>) {
    for Grown { id, by } in grown {
        if let Some((ti, ci)) = p.find_clip(sheet_id, id) {
            let mut c = p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
            c.duration += by;
            clear_range(p, sheet_id, ti, c.start, c.end());
            place(p, sheet_id, ti, c);
        }
    }
}

fn take_own(p: &mut Project, sheet_id: &SheetId, tails: &mut [Tail]) -> Result<Vec<Taken>> {
    let mut forms = Vec::new();
    let mut ids = Vec::new();
    for tail in tails {
        for form in std::mem::take(&mut tail.own) {
            ids.push((form.id, tail.id));
            forms.push(form);
        }
    }
    let mut own = linked::take(p, sheet_id, &ids)?;
    for (part, form) in own.iter_mut().zip(forms) {
        part.clip = form;
        part.clip.start -= p.clip(sheet_id, part.lead).map_or(0, |c| c.start);
    }
    Ok(own)
}

fn fit_beside(p: &mut Project, sheet_id: &SheetId, mut own: Vec<Taken>) {
    for part in &mut own {
        part.clip.start += p.clip(sheet_id, part.lead).map_or(0, |c| c.start);
    }
    fit_in(p, sheet_id, own);
}

pub(super) fn fit_in(p: &mut Project, sheet_id: &SheetId, parts: Vec<Taken>) {
    let mut over = Vec::new();
    for part in parts {
        let ti = p
            .tracks(sheet_id)
            .index_of(part.track)
            .expect("tracks stay");
        match between(
            part.clip.view(),
            room(p, sheet_id, ti, &part, &Later::default()),
        ) {
            Some(clip) => place(p, sheet_id, ti, clip),
            None => over.extend(part.clip.from_zero().map(|clip| (ti, clip))),
        }
    }
    let ids = over.iter().map(|(_, clip)| clip.id).collect();
    for (ti, clip) in over {
        place(p, sheet_id, ti, clip);
    }
    follow::settle(p, sheet_id, &ids);
}

fn between(c: Timed<&Clip>, (from, until): (i64, i64)) -> Option<Timed> {
    let (a, b) = (c.start.max(from), c.end().min(until));
    (a < b).then(|| {
        let mut c = c.cloned();
        c.move_head(a - c.start);
        c.duration = b - a;
        c
    })
}

fn room(p: &Project, sheet_id: &SheetId, ti: usize, part: &Taken, later: &Later) -> (i64, i64) {
    let row = p.tracks(sheet_id).at(ti);
    let [before, after] = part.beside.map(|id| row.index_of(id?));
    let next = after.or(before.map(|k| k + 1));
    let next = next.unwrap_or(match part.beside[1] {
        Some(_) => 0,
        None => row.clips.len(),
    });
    let moved = |c: Timed<&Clip>, t: i64| t + later.shift(ti, c.start);
    let before = next.checked_sub(1).map(|k| row.clips.at(k));
    let from = before.map_or(0, |c| moved(c, c.end()));
    let until = (row.clips.get(next)).map_or(i64::MAX, |c| moved(c, c.start));
    (from, until)
}

fn share_track(p: &Project, sheet_id: &SheetId, id: ClipId) -> bool {
    let mut tracks = HashSet::new();
    let ids = std::iter::once(id).chain(p.tied(sheet_id, id));
    !(ids.filter_map(|x| p.find_clip(sheet_id, x))).all(|(ti, _)| tracks.insert(ti))
}

pub(super) fn trim_tails(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    ripple: Option<bool>,
    mut size: impl FnMut(&mut Project, ClipId) -> Result<Option<Tail>>,
) -> Result<()> {
    let mut sized = |p: &mut Project, ids: Vec<ClipId>| -> Result<Vec<Tail>> {
        let mut tails = Vec::new();
        for id in ids {
            let tail = size(p, id)?;
            tails.extend(tail.filter(|t| t.by != 0 || t.gap != 0 || !t.own.is_empty()));
        }
        Ok(tails)
    };
    let (mut free, mut below, mut held) = (Vec::new(), Vec::new(), ids);
    if !held.iter().any(|&id| share_track(p, sheet_id, id)) {
        let main = main_index(p, sheet_id);
        let moves_on = |&id: &ClipId| {
            let at = p.find_clip(sheet_id, id);
            at.is_some_and(|(ti, ci)| {
                ripples(
                    p,
                    sheet_id,
                    ti,
                    p.tracks(sheet_id).at(ti).clips.at(ci).start,
                    ripple,
                )
            })
        };
        let on_main = |&id: &ClipId| p.find_clip(sheet_id, id).is_some_and(|(ti, _)| ti == main);
        (free, held) = held.into_iter().partition(moves_on);
        (below, free) = free.into_iter().partition(on_main);
    }
    let free = sized(p, free)?;
    trim_free(p, sheet_id, free)?;
    let below = sized(p, below)?;
    if !below.is_empty() {
        trim_main(p, sheet_id, main_index(p, sheet_id), below)?;
    }
    for id in held {
        for Tail {
            id,
            by,
            gap,
            own,
            was,
        } in sized(p, vec![id])?
        {
            if by != 0 || !own.is_empty() {
                trim_group_from(p, sheet_id, id, (Edge::Tail, by), ripple, own, was.as_ref())?;
            }
            if gap > 0 {
                gap_after(p, sheet_id, id, gap, ripple)?;
            }
        }
    }
    Ok(())
}

fn trim_main(p: &mut Project, sheet_id: &SheetId, main: usize, mut tails: Vec<Tail>) -> Result<()> {
    let last = p.tracks(sheet_id).at(main).end();
    let mut moves = Vec::new();
    let mut grown = Vec::new();
    let own = take_own(p, sheet_id, &mut tails)?;
    for Tail {
        id, by, gap, was, ..
    } in tails
    {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let end = p.tracks(sheet_id).at(ti).clips.at(ci).end();
        moves.push((end, if end < last { by + gap } else { by }));
        let duration = longer(p, sheet_id, (ti, ci), by, was.as_ref())?;
        for (other, _) in linked::tied_to(p, sheet_id, id) {
            let (oti, oci) = locate(p, sheet_id, other)?;
            let duration = longer(p, sheet_id, (oti, oci), by, None)?;
            match by > 0 {
                true => grown.push(Grown { id: other, by }),
                false => p.tracks_mut(sheet_id).clip_mut(oti, oci).duration = duration,
            }
        }
        p.tracks_mut(sheet_id).clip_mut(ti, ci).duration = duration;
    }
    moves.sort_unstable();
    let steps = follow::Steps::new(&moves, i64::MAX);
    follow::follow(p, sheet_id, |_, x| {
        let gone = steps.cut(x).is_some();
        (!gone).then(|| steps.place(x))
    });
    p.tracks_mut(sheet_id).clips_mut(main).shift_after(&moves);
    grow(p, sheet_id, grown);
    fit_beside(p, sheet_id, own);
    Ok(())
}

fn trim_free(p: &mut Project, sheet_id: &SheetId, mut tails: Vec<Tail>) -> Result<()> {
    type Moves = BTreeMap<usize, Vec<(i64, i64)>>;
    let (mut trims, mut gaps, mut moves) = (Moves::new(), Moves::new(), Moves::new());
    for Tail { by, own, .. } in &tails {
        for form in own {
            let (ti, ci) = locate(p, sheet_id, form.id)?;
            let end = p.tracks(sheet_id).at(ti).clips.at(ci).end();
            trims.entry(ti).or_default().push((end, *by));
            moves.entry(ti).or_default().push((end, *by));
        }
    }
    let own = take_own(p, sheet_id, &mut tails)?;
    for Tail {
        id, by, gap, was, ..
    } in tails
    {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let end = p.tracks(sheet_id).at(ti).clips.at(ci).end();
        trims.entry(ti).or_default().push((end, by));
        gaps.entry(ti).or_default().push((end, gap));
        moves.entry(ti).or_default().push((end, by + gap));
        let duration = longer(p, sheet_id, (ti, ci), by, was.as_ref())?;
        for (other, _) in linked::tied_to(p, sheet_id, id) {
            let (oti, oci) = locate(p, sheet_id, other)?;
            let end = p.tracks(sheet_id).at(oti).clips.at(oci).end();
            let duration = longer(p, sheet_id, (oti, oci), by, None)?;
            trims.entry(oti).or_default().push((end, by));
            moves.entry(oti).or_default().push((end, by));
            p.tracks_mut(sheet_id).clip_mut(oti, oci).duration = duration;
        }
        p.tracks_mut(sheet_id).clip_mut(ti, ci).duration = duration;
    }
    for &ti in moves.keys() {
        let listed = |all: &mut Moves| {
            let mut list = all.remove(&ti).unwrap_or_default();
            list.sort_unstable();
            list
        };
        layers::shift_after(p, sheet_id, ti, &listed(&mut trims), &listed(&mut gaps))?;
    }
    follow::rows(p, sheet_id, &moves);
    fit_beside(p, sheet_id, own);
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
    pub(crate) fn shift(&self, ti: usize, t: i64) -> i64 {
        self.rows.get(&ti).map_or(0, |moves| shift(moves, t))
    }

    fn place(&mut self, p: &mut Project, sheet_id: &SheetId, ti: usize, at: i64) -> i64 {
        let moves = self.rows.get(&ti).map_or(&[][..], Vec::as_slice);
        taken_place(moves, self.until, at).unwrap_or_else(|| {
            self.settle(p, sheet_id);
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

    fn cues(&mut self, p: &mut Project, sheet_id: &SheetId, at: i64, by: i64) {
        let row = taken_place(&self.cues, self.until, at).unwrap_or_else(|| {
            self.settle(p, sheet_id);
            at
        });
        match by < 0 {
            true => self.cuts.cut(p, sheet_id, (at + by, row)),
            false => self.cuts.split(p, sheet_id, row),
        }
        push(&mut self.cues, row, by);
        self.moves(at, by);
    }

    fn step(&mut self) {
        let next = self.until.into_iter().chain(self.next.take()).min();
        self.until = next;
    }

    fn reach(&mut self, p: &mut Project, sheet_id: &SheetId, ids: &[ClipId]) {
        let Some(until) = self.until else {
            return;
        };
        let near = |&id: &ClipId| p.clip(sheet_id, id).is_none_or(|c| c.end() <= until);
        if !lookup::linked::with_ties(p, sheet_id, ids).iter().all(near) {
            self.settle(p, sheet_id);
        }
    }

    pub(crate) fn settle(&mut self, p: &mut Project, sheet_id: &SheetId) {
        let Self {
            rows, cues, cuts, ..
        } = std::mem::take(self);
        for (ti, moves) in rows {
            let moves: Vec<(i64, i64)> = moves.iter().rev().map(|m| (m.at, m.by)).collect();
            p.tracks_mut(sheet_id).clips_mut(ti).shift_after(&moves);
        }
        if !cues.is_empty() {
            cuts.settle(p, sheet_id);
            subtitles::shifted(p, sheet_id, |x| x + shift(&cues, x));
        }
    }
}

struct Away {
    part: Taken,
    was: Clip,
    end: i64,
    shift: i64,
}

pub(super) fn tails_across(
    p: &mut Project,
    sheet_id: &SheetId,
    tails: Vec<Tail>,
    later: &mut Later,
) -> Result<()> {
    let ids: Vec<ClipId> = tails.iter().map(|t| t.id).collect();
    later.reach(p, sheet_id, &ids);
    let (mut active, mut still): (Vec<Tail>, Vec<Tail>) =
        tails.into_iter().partition(|t| t.by != 0);
    if still.iter().any(|t| !t.own.is_empty()) {
        later.settle(p, sheet_id);
        let own = take_own(p, sheet_id, &mut still)?;
        fit_beside(p, sheet_id, own);
    }
    active.sort_by_key(|t| p.find_clip(sheet_id, t.id).map(|(ti, _)| ti));
    let mut ids = Vec::new();
    for &Tail { id, .. } in &active {
        ids.push((id, id));
        ids.extend(linked::tied_to(p, sheet_id, id));
    }
    let mut away = Vec::new();
    for mut part in linked::take(p, sheet_id, &ids)? {
        let end = part.clip.end();
        let tail = active.iter().find(|t| t.id == part.lead).expect("taken");
        let was = if part.clip.id == tail.id {
            tail.was.clone().unwrap_or_else(|| part.clip.clip.clone())
        } else {
            part.clip.clip.clone()
        };
        match tail.own.iter().find(|form| form.id == part.clip.id) {
            Some(form) => part.clip.clone_from(form),
            None => part.clip.duration += tail.by,
        }
        let shift = tail.by;
        away.push(Away {
            part,
            was,
            end,
            shift,
        });
    }
    let Some((first, sync_by)) = away.first().map(|a| (a.end, a.shift)) else {
        return Ok(());
    };
    let least = (-sync_by).max(0);
    let mut edits: HashMap<usize, i64> = HashMap::new();
    for ti in 0..p.tracks(sheet_id).len() {
        let t = p.tracks(sheet_id).at(ti);
        let home = away.iter().find(|a| a.part.track == t.id);
        if t.locked || (home.is_none() && !t.sync_lock) {
            continue;
        }
        let (at, by) = match home {
            Some(a) => (a.end, a.shift),
            None => (
                edit_near(p, sheet_id, ti, first, least, later).unwrap_or(first),
                sync_by,
            ),
        };
        edits.insert(ti, at);
        let row = later.place(p, sheet_id, ti, at);
        if home.is_some() {
            layers::spanning(p, sheet_id, ti, at, at, by)?;
        }
        match by > 0 {
            true => drop(split_at(p, sheet_id, ti, row)),
            false => clear_range(p, sheet_id, ti, at + by, row),
        }
        layers::shift(p, sheet_id, ti, at, by);
        later.row(ti, (at, row), by);
    }
    later.cues(p, sheet_id, first, sync_by);
    for Away { part, was, end, .. } in away {
        let ti = p
            .tracks(sheet_id)
            .index_of(part.track)
            .expect("tracks stay");
        check_trimmed(p, &was, &part.clip)?;
        let here = between(part.clip.view(), room(p, sheet_id, ti, &part, later));
        match here.filter(|c| c.start < end && edits.get(&ti) == Some(&end)) {
            Some(clip) => place(p, sheet_id, ti, clip),
            None => {
                later.settle(p, sheet_id);
                fit_in(p, sheet_id, vec![part]);
            }
        }
    }
    later.step();
    Ok(())
}

pub(super) fn gaps_across(
    p: &mut Project,
    sheet_id: &SheetId,
    gaps: &[(ClipId, i64)],
    later: &mut Later,
) -> Result<()> {
    let mut active: Vec<(usize, ClipId, i64)> = gaps
        .iter()
        .filter(|(_, frames)| *frames > 0)
        .map(|&(id, frames)| Ok((locate(p, sheet_id, id)?.0, id, frames)))
        .collect::<Result<_>>()?;
    if active.is_empty() {
        return Ok(());
    }
    active.sort_by_key(|(ti, ..)| *ti);
    let sync_frames = active[0].2;
    let mut first = None;
    let mut homes: BTreeMap<usize, (i64, i64)> = BTreeMap::new();
    for (_, id, frames) in active {
        let parts = lookup::linked::parts(p, sheet_id, &[id]);
        let lead = parts.leads.first().copied().unwrap_or(id);
        for id in std::iter::once(lead).chain(parts.rest.iter().map(|&(id, _)| id)) {
            let (ti, ci) = locate(p, sheet_id, id)?;
            let end = p.tracks(sheet_id).at(ti).clips.at(ci).end();
            first.get_or_insert(end);
            homes.entry(ti).or_insert((end, frames));
        }
    }
    let Some(first) = first else {
        return Ok(());
    };
    for ti in 0..p.tracks(sheet_id).len() {
        let t = p.tracks(sheet_id).at(ti);
        let home = homes.get(&ti).copied();
        if t.locked || (home.is_none() && !t.sync_lock) {
            continue;
        }
        let (at, frames) = home.unwrap_or_else(|| {
            let near = edit_near(p, sheet_id, ti, first, 0, later);
            (near.unwrap_or(first), sync_frames)
        });
        let row = later.place(p, sheet_id, ti, at);
        match home.is_some() {
            true => layers::spanning(p, sheet_id, ti, at, at, frames)?,
            false => drop(split_at(p, sheet_id, ti, row)),
        }
        layers::shift(p, sheet_id, ti, at, frames);
        later.row(ti, (at, row), frames);
    }
    later.cues(p, sheet_id, first, sync_frames);
    later.step();
    Ok(())
}
