use std::collections::{BTreeMap, HashMap, HashSet};
use vidcut_project::model::SheetId;

use vidcut_project::model::{Clip, ClipId, Clips, Project, Timed, TrackKind};

use super::{linked, split_one, subtitles, tracks};
use vidcut_project::lookup::main_index;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rider {
    Picture,
    Sound,
    Cue,
}

struct Step {
    from: i64,
    at: i64,
    by: i64,
}

pub(super) struct Steps(Vec<Step>);

impl Steps {
    pub(crate) fn new(edits: &[(i64, i64)], end: i64) -> Self {
        let mut edits = edits.to_vec();
        edits.sort_unstable();
        let mut sum = 0;
        let steps = edits.into_iter().map(|(at, by)| {
            sum += if at < end { by } else { 0 };
            Step {
                from: at + by.min(0),
                at,
                by: sum,
            }
        });
        Self(steps.collect())
    }

    fn passed(&self, x: i64) -> usize {
        self.0.partition_point(|s| s.at <= x)
    }

    fn shift(&self, x: i64) -> i64 {
        let last = self.passed(x).checked_sub(1);
        last.map_or(0, |k| self.0[k].by)
    }

    pub(crate) fn place(&self, x: i64) -> i64 {
        x + self.shift(x)
    }

    pub(crate) fn cut(&self, x: i64) -> Option<i64> {
        let next = self.0.get(self.passed(x)).filter(|s| s.from <= x)?;
        Some(next.from + self.shift(x))
    }
}

pub(super) fn over<T: Copy>(spans: &[((i64, i64), T)], x: i64) -> Option<T> {
    let near = spans.partition_point(|((_, end), _)| *end <= x);
    let ((start, _), over) = spans.get(near)?;
    (*start <= x).then_some(*over)
}

pub(super) fn ripple(p: &mut Project, sheet_id: &SheetId, edits: &[(i64, i64)]) {
    let main = main_index(p, sheet_id);
    let steps = Steps::new(edits, p.tracks(sheet_id).at(main).end());
    follow(p, sheet_id, |rider, x| {
        let gone = rider == Rider::Cue && steps.cut(x).is_some();
        (!gone).then(|| steps.place(x))
    });
    p.tracks_mut(sheet_id).clips_mut(main).shift_after(edits);
}

pub(super) fn follow(
    p: &mut Project,
    sheet_id: &SheetId,
    place: impl Fn(Rider, i64) -> Option<i64>,
) {
    let moved = carry(p, sheet_id, place);
    settle(p, sheet_id, &moved);
}

pub(super) fn rows(p: &mut Project, sheet_id: &SheetId, edits: &BTreeMap<usize, Vec<(i64, i64)>>) {
    let steps = |(&ti, edits): (&usize, &Vec<(i64, i64)>)| (ti, Steps::new(edits, i64::MAX));
    let all: BTreeMap<usize, Steps> = edits.iter().map(steps).collect();
    let homes = Homes::new(p, sheet_id);
    let mut groups: HashMap<(usize, i64), i64> = HashMap::new();
    for (&ti, steps) in &all {
        for c in p.tracks(sheet_id).at(ti).clips {
            let (home, x) = homes.of(ti, c);
            let mut by = steps.shift(c.start);
            if !all.contains_key(&home) {
                by = by.max(steps.shift(x));
            }
            let most = groups.entry((home, x)).or_insert(by);
            *most = by.max(*most);
        }
    }
    let moved = land(p, sheet_id, |_, home, x| {
        Some(x + groups.get(&(home, x)).copied().unwrap_or(0))
    });
    settle(p, sheet_id, &moved);
}

struct Homes<'a> {
    rows: Vec<usize>,
    leads: HashMap<u32, (usize, Vec<Timed<&'a Clip>>)>,
}

impl<'a> Homes<'a> {
    fn new(p: &'a Project, sheet_id: &SheetId) -> Self {
        let main = main_index(p, sheet_id);
        let mut rows = vec![main];
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let others = p.tracks_of(sheet_id, kind).into_iter();
            rows.extend(others.filter(|&ti| ti != main && !p.tracks(sheet_id).at(ti).locked));
        }
        let mut leads: HashMap<u32, (usize, Vec<Timed<&Clip>>)> = HashMap::new();
        for &ti in &rows {
            for c in p.tracks(sheet_id).at(ti).clips {
                let Some(link) = c.link else {
                    continue;
                };
                let (home, clips) = leads.entry(link).or_insert((ti, Vec::new()));
                if *home == ti {
                    clips.push(c);
                }
            }
        }
        Self { rows, leads }
    }

    fn of(&self, ti: usize, c: Timed<&Clip>) -> (usize, i64) {
        let lead = || {
            let (home, clips) = self.leads.get(&c.link?)?;
            let clips = (*home != ti).then_some(std::slice::from_ref(clips))?;
            linked::lead_of(c, clips).map(|lead| (*home, lead.start))
        };
        lead().unwrap_or((ti, c.start))
    }
}

fn land(
    p: &mut Project,
    sheet_id: &SheetId,
    place: impl Fn(usize, usize, i64) -> Option<i64>,
) -> HashSet<ClipId> {
    let homes = Homes::new(p, sheet_id);
    let mut changes: Vec<(usize, usize, Option<i64>)> = Vec::new();
    for &ti in &homes.rows[1..] {
        for (ci, c) in p.tracks(sheet_id).at(ti).clips.iter().enumerate() {
            let (home, under) = homes.of(ti, c);
            let start = place(ti, home, under).map(|x| c.start + x - under);
            let start = start.filter(|start| start + c.duration > 0);
            if start != Some(c.start) {
                changes.push((ti, ci, start));
            }
        }
    }
    let mut moved = HashSet::new();
    for (ti, ci, start) in changes.into_iter().rev() {
        match start {
            Some(start) => {
                let mut row = p.tracks_mut(sheet_id).clips_mut(ti);
                row.slide(ci..ci + 1, start - row.view().at(ci).start);
                if start < 0 {
                    row.edit(ci).move_head(-start);
                }
                moved.insert(row.view().at(ci).id);
            }
            None => drop(p.tracks_mut(sheet_id).clips_mut(ti).remove(ci)),
        }
    }
    moved
}

pub(super) fn carry(
    p: &mut Project,
    sheet_id: &SheetId,
    place: impl Fn(Rider, i64) -> Option<i64>,
) -> HashSet<ClipId> {
    let mut sound = p.tracks_of(sheet_id, TrackKind::Audio);
    sound.retain(|&ti| !p.tracks(sheet_id).at(ti).locked);
    let moved = land(p, sheet_id, |ti, _, x| match sound.contains(&ti) {
        true => place(Rider::Sound, x),
        false => place(Rider::Picture, x),
    });
    for ti in sound {
        for k in 1..=p.tracks(sheet_id).at(ti).layers.len() {
            let mut layer = p.tracks_mut(sheet_id).row_mut(ti, k);
            layer.retain(|c| place(Rider::Sound, c.start).is_some());
            let now = |c: Timed<&Clip>| place(Rider::Sound, c.start).unwrap_or(c.start);
            layer.each(|c| now(c) != c.start, |c| c.start = now(c.view()));
        }
        p.tracks_mut(sheet_id).track_mut(ti).drop_empty_layers();
    }
    subtitles::remap(p, sheet_id, |x| place(Rider::Cue, x));
    moved
}

pub(super) fn replace_to(p: &mut Project, sheet_id: &SheetId, old_end: i64, by: i64) {
    let steps = Steps::new(&[(old_end, by)], i64::MAX);
    let main = main_index(p, sheet_id);
    let mut landings = Vec::new();
    for (ti, t) in p.tracks(sheet_id).iter().enumerate() {
        let later = t.clips.partition_point(|c| c.start < old_end);
        if by < 0
            && ti != main
            && !t.locked
            && let Some(first) = t.clips.get(later)
        {
            landings.push((ti, first.start + by));
        }
    }
    let moved = carry(p, sheet_id, |rider, x| match (steps.cut(x), rider) {
        (None, _) | (_, Rider::Sound) => Some(steps.place(x)),
        (_, Rider::Picture) => None,
        (cut, Rider::Cue) => cut,
    });
    for (ti, at) in landings {
        let clips = p.tracks(sheet_id).at(ti).clips;
        let over = clips.placed().position(|c| c.start < at && at < c.end());
        if let Some(ci) = over {
            split_one(p, sheet_id, (ti, ci), at);
        }
        p.tracks_mut(sheet_id)
            .clips_mut(ti)
            .retain(|c| c.start < at || moved.contains(&c.id));
    }
    settle(p, sheet_id, &moved);
    move_later_markers(p, sheet_id, old_end, by);
}

fn move_later_markers(p: &mut Project, sheet_id: &SheetId, old_end: i64, by: i64) {
    let (mut later, mut stayed): (Vec<_>, Vec<_>) = std::mem::take(p.markers_mut(sheet_id))
        .into_iter()
        .partition(|m| m.at >= old_end);
    for m in &mut later {
        m.at += by;
    }
    let landed: HashSet<i64> = later.iter().map(|m| m.at).collect();
    stayed.retain(|m| !landed.contains(&m.at));
    stayed.append(&mut later);
    stayed.sort_by_key(|m| m.at);
    *p.markers_mut(sheet_id) = stayed.into();
}

fn overlapping(row: Clips<'_>, moved: &HashSet<ClipId>) -> Vec<usize> {
    let clips: Vec<(Timed<&Clip>, bool)> = row.iter().map(|c| (c, moved.contains(&c.id))).collect();
    let mut later = clips.iter().filter(|(_, moved)| !moved).peekable();
    let (mut end, mut over) = (i64::MIN, Vec::new());
    for (at, (c, moved)) in clips.iter().enumerate() {
        if !moved {
            later.next();
        } else if end > c.start || later.peek().is_some_and(|(next, _)| next.start < c.end()) {
            over.push(at);
            continue;
        }
        end = end.max(c.end());
    }
    over
}

pub(crate) fn settle(p: &mut Project, sheet_id: &SheetId, moved: &HashSet<ClipId>) {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let mut k = 0;
        while k < p.tracks_of(sheet_id, kind).len() {
            let ti = p.tracks_of(sheet_id, kind)[k];
            if ti == main_index(p, sheet_id) {
                k += 1;
                continue;
            }
            let row = p.tracks(sheet_id).at(ti).clips;
            if row.are_apart() {
                k += 1;
                continue;
            }
            if !row.placed().is_sorted_by_key(|c| c.start) {
                p.tracks_mut(sheet_id).clips_mut(ti).sort();
            }
            let over = overlapping(p.tracks(sheet_id).at(ti).clips, moved);
            if !over.is_empty() {
                let bumped = p.tracks_mut(sheet_id).clips_mut(ti).take_at(&over);
                let mut n = k + 1;
                loop {
                    let to = tracks::nth(p, sheet_id, kind, n);
                    if !p.tracks(sheet_id).at(to).locked {
                        let mut row = p.tracks_mut(sheet_id).clips_mut(to);
                        row.sort();
                        for c in bumped {
                            let at = row.view().partition_point(|x| x.start <= c.start);
                            row.insert(at, c);
                        }
                        break;
                    }
                    n += 1;
                }
            }
            k += 1;
        }
    }
}
