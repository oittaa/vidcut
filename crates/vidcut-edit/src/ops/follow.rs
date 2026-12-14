use std::collections::{BTreeMap, HashMap, HashSet};

use vidcut_project::model::{Clip, ClipRef, MAIN, Project, RowNo, TrackKind};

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

pub(super) fn ripple(p: &mut Project, edits: &[(i64, i64)]) {
    let main = main_index(p);
    let steps = Steps::new(edits, p.tracks.at(main).end());
    follow_steps(p, &steps, Some(edits), |rider, x| {
        let gone = rider == Rider::Cue && steps.cut(x).is_some();
        (!gone).then(|| steps.place(x))
    });
}

pub(super) fn follow_steps(
    p: &mut Project,
    steps: &Steps,
    main_edits: Option<&[(i64, i64)]>,
    place: impl Fn(Rider, i64) -> Option<i64>,
) {
    p.tracks.refresh_link_spread();
    let spread = p.tracks.link_spread();
    let main = main_index(p);
    let mut unlocked = vec![main];
    let mut sound = Vec::new();
    for kind in [TrackKind::Video, TrackKind::Audio] {
        for ti in p.tracks_of(kind) {
            if ti != main && !p.tracks.at(ti).locked {
                unlocked.push(ti);
                if kind == TrackKind::Audio {
                    sound.push(ti);
                }
            }
        }
    }
    let all_sorted = unlocked.iter().enumerate().all(|(idx, &ti)| {
        let t = p.tracks.at(ti);
        idx == 0 && main_edits.is_none() || t.clips.is_sorted()
    }) && sound.iter().all(|&ti| {
        let t = p.tracks.at(ti);
        (1..=t.layers.len()).all(|k| t.row(k).is_none_or(|r| r.is_sorted()))
    });
    if !all_sorted {
        follow(p, place);
        if let Some(edits) = main_edits {
            p.tracks.clips_mut(main).shift_after(edits);
        }
        return;
    }
    let zones = boundary_zones(steps, main_edits.unwrap_or(&[]), spread);
    let mut bulk_batch: Vec<(usize, usize, std::ops::Range<usize>, i64)> = Vec::new();
    let mut bulk_layer0: HashMap<RowNo, Vec<std::ops::Range<usize>>> = HashMap::new();
    let mut uniform = main_edits.is_some();
    for (idx, &ti) in unlocked.iter().enumerate() {
        if idx == 0 && main_edits.is_none() {
            continue;
        }
        let clips = p.tracks.at(ti).clips;
        let row_no = clips.order().row();
        let len = clips.len();
        let mut cursor = 0usize;
        for &(zlo, zhi) in &zones {
            let a = clips.partition_point(|c| c.start < zlo);
            if cursor < a {
                let sample = zlo.saturating_sub(1);
                let step_d = steps.shift(sample);
                let delta = if idx == 0 {
                    let md = main_shift(main_edits.unwrap_or(&[]), sample);
                    uniform &= md == step_d;
                    md
                } else {
                    if let Some(me) = main_edits {
                        uniform &= main_shift(me, sample) == step_d;
                    }
                    step_d
                };
                if delta != 0 {
                    bulk_batch.push((ti, 0, cursor..a, delta));
                    if idx > 0 {
                        bulk_layer0.entry(row_no).or_default().push(cursor..a);
                    }
                }
            }
            let b = clips.partition_point(|c| c.start <= zhi);
            cursor = b.max(a);
        }
        if cursor < len {
            let sample = zones.last().map_or(0, |&(_, zhi)| zhi.saturating_add(1));
            let step_d = steps.shift(sample);
            let delta = if idx == 0 {
                let md = main_shift(main_edits.unwrap_or(&[]), sample);
                uniform &= md == step_d;
                md
            } else {
                if let Some(me) = main_edits {
                    uniform &= main_shift(me, sample) == step_d;
                }
                step_d
            };
            if delta != 0 {
                bulk_batch.push((ti, 0, cursor..len, delta));
                if idx > 0 {
                    bulk_layer0.entry(row_no).or_default().push(cursor..len);
                }
            }
        }
    }
    for &ti in &sound {
        for k in 1..=p.tracks.at(ti).layers.len() {
            let Some(clips) = p.tracks.at(ti).row(k) else {
                continue;
            };
            let len = clips.len();
            let mut cursor = 0usize;
            for &(zlo, zhi) in &zones {
                let a = clips.partition_point(|c| c.start < zlo);
                if cursor < a {
                    let delta = steps.shift(zlo.saturating_sub(1));
                    if delta != 0 {
                        bulk_batch.push((ti, k, cursor..a, delta));
                    }
                }
                let b = clips.partition_point(|c| c.start <= zhi);
                cursor = b.max(a);
            }
            if cursor < len {
                let sample = zones.last().map_or(0, |&(_, zhi)| zhi.saturating_add(1));
                let delta = steps.shift(sample);
                if delta != 0 {
                    bulk_batch.push((ti, k, cursor..len, delta));
                }
            }
        }
    }
    let sound_set: HashSet<usize> = sound.iter().copied().collect();
    let homes = Homes::boundary(p, &zones, spread);
    let mut changes: Vec<(usize, usize, usize, Option<i64>)> = Vec::new();
    for &ti in &homes.rows[1..] {
        let rider = match sound_set.contains(&ti) {
            true => Rider::Sound,
            false => Rider::Picture,
        };
        let clips = p.tracks.at(ti).clips;
        for &(zlo, zhi) in &zones {
            let a = clips.partition_point(|c| c.start < zlo);
            let b = clips.partition_point(|c| c.start <= zhi);
            let part = clips.part(a..b);
            for (k, (pl, c)) in part.placed().zip(part.iter()).enumerate() {
                let (home, under) = homes.of(ti, c);
                let _ = home;
                let start = place(rider, under).map(|x| c.start + x - under);
                let start = start.filter(|start| start + c.duration > 0);
                if start != Some(c.start) {
                    changes.push((ti, a + k, pl.no().index(), start));
                }
            }
        }
    }
    let mut layer_changes: Vec<(usize, usize, usize, Option<i64>)> = Vec::new();
    for &ti in &sound {
        for k in 1..=p.tracks.at(ti).layers.len() {
            let Some(clips) = p.tracks.at(ti).row(k) else {
                continue;
            };
            for &(zlo, zhi) in &zones {
                let a = clips.partition_point(|c| c.start < zlo);
                let b = clips.partition_point(|c| c.start <= zhi);
                for (off, c) in clips.part(a..b).iter().enumerate() {
                    let next = place(Rider::Sound, c.start);
                    if next != Some(c.start) {
                        layer_changes.push((ti, k, a + off, next));
                    }
                }
            }
        }
    }
    let mut main_changes: Vec<(usize, Option<i64>)> = Vec::new();
    if let Some(edits) = main_edits {
        let clips = p.tracks.at(main).clips;
        for &(zlo, zhi) in &zones {
            let a = clips.partition_point(|c| c.start < zlo);
            let b = clips.partition_point(|c| c.start <= zhi);
            for (off, pl) in clips.part(a..b).placed().enumerate() {
                let by = main_shift(edits, pl.start);
                if by != 0 {
                    let next = pl.start + by;
                    let start = (next >= 0 || next + (pl.end() - pl.start) > 0).then_some(next);
                    main_changes.push((a + off, start));
                }
            }
        }
    }
    p.tracks.shift_rows(&bulk_batch, uniform);
    let mut boundary_moved: HashSet<usize> = HashSet::new();
    let mut removed_on: HashMap<RowNo, Vec<usize>> = HashMap::new();
    for (ti, ci, no, start) in changes.into_iter().rev() {
        match start {
            Some(start) => {
                let mut c = p.tracks.clip_mut(ti, ci);
                c.start = start;
                c.move_head((-start).max(0));
                boundary_moved.insert(no);
            }
            None => {
                let row_no = p.tracks.at(ti).clips.order().row();
                p.tracks.clips_mut(ti).remove(ci);
                removed_on.entry(row_no).or_default().push(ci);
            }
        }
    }
    for v in removed_on.values_mut() {
        v.sort_unstable();
    }
    for (ti, k, ci, next) in layer_changes.into_iter().rev() {
        let mut layer = p.tracks.row_mut(ti, k);
        match next {
            Some(start) => layer.edit(ci).start = start,
            None => drop(layer.remove(ci)),
        }
    }
    for &ti in &sound {
        p.tracks.track_mut(ti).drop_empty_layers();
    }
    for (ci, start) in main_changes.into_iter().rev() {
        match start {
            Some(s) if s >= 0 => p.tracks.clip_mut(main, ci).start = s,
            Some(s) => {
                let mut row = p.tracks.clips_mut(main);
                let mut clip = row.remove(ci);
                clip.start = s;
                if let Some(c) = clip.from_zero() {
                    row.insert(ci, c);
                }
            }
            None => drop(p.tracks.clips_mut(main).remove(ci)),
        }
    }
    subtitles::remap(p, |x| place(Rider::Cue, x));
    settle_fast(p, &boundary_moved, &bulk_layer0, &removed_on);
}

fn main_shift(edits: &[(i64, i64)], x: i64) -> i64 {
    edits
        .iter()
        .filter(|&&(at, _)| x >= at)
        .map(|&(_, by)| by)
        .sum()
}

fn boundary_zones(steps: &Steps, main_edits: &[(i64, i64)], spread: i64) -> Vec<(i64, i64)> {
    let mut raw: Vec<(i64, i64)> = Vec::new();
    let mut min_neg = 0i64;
    for s in &steps.0 {
        raw.push((s.from.saturating_sub(spread), s.at.saturating_add(spread)));
        min_neg = min_neg.min(s.by);
    }
    for &(at, by) in main_edits {
        let from = at + by.min(0);
        raw.push((from.saturating_sub(spread), at.saturating_add(spread)));
        min_neg = min_neg.min(by);
    }
    if min_neg < 0 {
        raw.push((i64::MIN, (-min_neg).saturating_add(spread)));
    }
    raw.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (lo, hi) in raw {
        match merged.last_mut() {
            Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    merged
}

pub(super) fn follow(p: &mut Project, place: impl Fn(Rider, i64) -> Option<i64>) {
    let moved = carry(p, place);
    settle(p, &moved);
}

pub(super) fn rows(p: &mut Project, edits: &BTreeMap<usize, Vec<(i64, i64)>>) {
    if edits.is_empty() {
        return;
    }
    let steps = |(&ti, edits): (&usize, &Vec<(i64, i64)>)| (ti, Steps::new(edits, i64::MAX));
    let all: BTreeMap<usize, Steps> = edits.iter().map(steps).collect();
    let homes = Homes::new(p);
    let mut groups: HashMap<(usize, i64), i64> = HashMap::new();
    for (&ti, steps) in &all {
        for c in p.tracks.at(ti).clips {
            let (home, x) = homes.of(ti, c);
            let mut by = steps.shift(c.start);
            if !all.contains_key(&home) {
                by = by.max(steps.shift(x));
            }
            let most = groups.entry((home, x)).or_insert(by);
            *most = by.max(*most);
        }
    }
    let moved = land(p, |_, home, x| {
        Some(x + groups.get(&(home, x)).copied().unwrap_or(0))
    });
    settle(p, &moved);
}

struct Homes<'a> {
    rows: Vec<usize>,
    leads: HashMap<u32, (usize, Vec<ClipRef<'a>>)>,
}

impl<'a> Homes<'a> {
    fn new(p: &'a Project) -> Self {
        let main = main_index(p);
        let mut rows = vec![main];
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let others = p.tracks_of(kind).into_iter();
            rows.extend(others.filter(|&ti| ti != main && !p.tracks.at(ti).locked));
        }
        let mut leads: HashMap<u32, (usize, Vec<ClipRef<'a>>)> = HashMap::new();
        for &ti in &rows {
            for c in p.tracks.at(ti).clips {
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

    fn boundary(p: &'a Project, zones: &[(i64, i64)], spread: i64) -> Self {
        let main = main_index(p);
        let mut rows = vec![main];
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let others = p.tracks_of(kind).into_iter();
            rows.extend(others.filter(|&ti| ti != main && !p.tracks.at(ti).locked));
        }
        let mut leads: HashMap<u32, (usize, Vec<ClipRef<'a>>)> = HashMap::new();
        let mut seen: HashMap<u32, HashSet<usize>> = HashMap::new();
        for &ti in &rows {
            let clips = p.tracks.at(ti).clips;
            for &(zlo, zhi) in zones {
                let a = zlo.saturating_sub(spread).saturating_sub(1);
                let b = zhi.saturating_add(spread).saturating_add(1);
                let sub = clips.within(a, b);
                for (pl, c) in sub.placed().zip(sub.iter()) {
                    let Some(link) = c.link else {
                        continue;
                    };
                    let (home, group) = leads.entry(link).or_insert((ti, Vec::new()));
                    if *home == ti && seen.entry(link).or_default().insert(pl.no().index()) {
                        group.push(c);
                    }
                }
            }
        }
        Self { rows, leads }
    }

    fn of(&self, ti: usize, c: ClipRef<'_>) -> (usize, i64) {
        let lead = || {
            let (home, clips) = self.leads.get(&c.link?)?;
            let clips = (*home != ti).then_some(std::slice::from_ref(clips))?;
            linked::lead_of(c, clips).map(|lead| (*home, lead.start))
        };
        lead().unwrap_or((ti, c.start))
    }
}

fn land(p: &mut Project, place: impl Fn(usize, usize, i64) -> Option<i64>) -> HashSet<String> {
    let homes = Homes::new(p);
    let mut changes: Vec<(usize, usize, Option<i64>)> = Vec::new();
    for &ti in &homes.rows[1..] {
        for (ci, c) in p.tracks.at(ti).clips.iter().enumerate() {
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
                let mut c = p.tracks.clip_mut(ti, ci);
                c.start = start;
                c.move_head((-start).max(0));
                moved.insert(c.id.clone());
            }
            None => drop(p.tracks.clips_mut(ti).remove(ci)),
        }
    }
    moved
}

pub(super) fn carry(p: &mut Project, place: impl Fn(Rider, i64) -> Option<i64>) -> HashSet<String> {
    let mut sound = p.tracks_of(TrackKind::Audio);
    sound.retain(|&ti| !p.tracks.at(ti).locked);
    let moved = land(p, |ti, _, x| match sound.contains(&ti) {
        true => place(Rider::Sound, x),
        false => place(Rider::Picture, x),
    });
    for ti in sound {
        for k in 1..=p.tracks.at(ti).layers.len() {
            let mut layer = p.tracks.row_mut(ti, k);
            layer.retain(|c| place(Rider::Sound, c.start).is_some());
            let now = |c: ClipRef<'_>| place(Rider::Sound, c.start).unwrap_or(c.start);
            layer.each(|c| now(c) != c.start, |c| c.start = now(c.as_ref()));
        }
        p.tracks.track_mut(ti).drop_empty_layers();
    }
    subtitles::remap(p, |x| place(Rider::Cue, x));
    moved
}

pub(super) fn replace_to(p: &mut Project, old_end: i64, by: i64) {
    let steps = Steps::new(&[(old_end, by)], i64::MAX);
    let mut landings = Vec::new();
    for (ti, t) in p.tracks.iter().enumerate() {
        let later = t.clips.partition_point(|c| c.start < old_end);
        if by < 0
            && t.id != MAIN
            && !t.locked
            && let Some(first) = t.clips.get(later)
        {
            landings.push((ti, first.start + by));
        }
    }
    let moved = carry(p, |rider, x| match (steps.cut(x), rider) {
        (None, _) | (_, Rider::Sound) => Some(steps.place(x)),
        (_, Rider::Picture) => None,
        (cut, Rider::Cue) => cut,
    });
    for (ti, at) in landings {
        let clips = p.tracks.at(ti).clips;
        let over = clips.placed().position(|c| c.start < at && at < c.end());
        if let Some(ci) = over {
            split_one(p, (ti, ci), at);
        }
        p.tracks
            .clips_mut(ti)
            .retain(|c| c.start < at || moved.contains(c.id.as_str()));
    }
    settle(p, &moved);
    move_later_markers(p, old_end, by);
}

fn move_later_markers(p: &mut Project, old_end: i64, by: i64) {
    let (mut later, mut stayed): (Vec<_>, Vec<_>) = std::mem::take(&mut p.markers)
        .into_iter()
        .partition(|m| m.at >= old_end);
    for m in &mut later {
        m.at += by;
    }
    let landed: HashSet<i64> = later.iter().map(|m| m.at).collect();
    stayed.retain(|m| !landed.contains(&m.at));
    stayed.append(&mut later);
    stayed.sort_by_key(|m| m.at);
    p.markers = stayed.into();
}

fn place_bumped(p: &mut Project, to: usize, bumped: Vec<Clip>) {
    let mut dst = p.tracks.clips_mut(to);
    if !dst.view().is_sorted() {
        dst.sort();
    }
    for c in bumped {
        dst.place(c);
    }
}

fn shifted_index_ranges(
    ranges: Option<&Vec<std::ops::Range<usize>>>,
    removed: Option<&Vec<usize>>,
) -> Vec<std::ops::Range<usize>> {
    let Some(ranges) = ranges else {
        return Vec::new();
    };
    let rem = removed.map_or(&[][..], Vec::as_slice);
    ranges
        .iter()
        .map(|r| {
            let lo = r.start - rem.partition_point(|&i| i < r.start);
            let hi = r.end - rem.partition_point(|&i| i < r.end);
            lo..hi
        })
        .collect()
}

fn materialize_row(
    row: vidcut_project::model::Clips<'_>,
    boundary_moved: &HashSet<usize>,
    ranges: &[std::ops::Range<usize>],
) -> HashSet<usize> {
    let mut nos = boundary_moved.clone();
    for r in ranges {
        for pl in row.part(r.clone()).placed() {
            nos.insert(pl.no().index());
        }
    }
    nos
}

fn settle_fast(
    p: &mut Project,
    boundary_moved: &HashSet<usize>,
    bulk_layer0: &HashMap<RowNo, Vec<std::ops::Range<usize>>>,
    removed_on: &HashMap<RowNo, Vec<usize>>,
) {
    let mut bumped_ids: HashMap<RowNo, HashSet<String>> = HashMap::new();
    let mut materialized: HashMap<RowNo, HashSet<usize>> = HashMap::new();
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let mut k = 0;
        while k < p.tracks_of(kind).len() {
            let ti = p.tracks_of(kind)[k];
            if p.tracks.at(ti).id == MAIN {
                k += 1;
                continue;
            }
            let row_no = p.tracks.at(ti).clips.order().row();
            let bumped_here = bumped_ids.remove(&row_no).unwrap_or_default();
            if p.tracks.at(ti).clips.is_disjoint() && bumped_here.is_empty() {
                k += 1;
                continue;
            }
            let (moved_nos, shifted_ranges) = match materialized.remove(&row_no) {
                Some(nos) => (Some(nos), Vec::new()),
                None => {
                    let ranges =
                        shifted_index_ranges(bulk_layer0.get(&row_no), removed_on.get(&row_no));
                    let row = p.tracks.at(ti).clips;
                    let nos = match row.is_sorted() {
                        true => None,
                        false => Some(materialize_row(row, boundary_moved, &ranges)),
                    };
                    (nos, ranges)
                }
            };
            let mut keep = p.tracks.clips_mut(ti);
            keep.sort();
            if keep.view().is_disjoint() {
                k += 1;
                continue;
            }
            let mut take_at: Vec<usize> = {
                let view = keep.view();
                let mut idxs = view.overlapping_indices();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter(|&at| {
                        let pl = view.placed_at(at).expect("valid overlap index");
                        let bulk_hit = match &moved_nos {
                            Some(nos) => nos.contains(&pl.no().index()),
                            None => {
                                boundary_moved.contains(&pl.no().index())
                                    || shifted_ranges.iter().any(|r| r.contains(&at))
                            }
                        };
                        bulk_hit || bumped_here.contains(view.at(at).id.as_str())
                    })
                    .collect()
            };
            take_at.sort_unstable();
            let mut taken = Vec::with_capacity(take_at.len());
            for at in take_at.into_iter().rev() {
                taken.push(keep.remove(at));
            }
            let mut bumped = Vec::new();
            for c in taken.into_iter().rev() {
                match keep.view().any_within(c.start, c.end()) {
                    true => bumped.push(c),
                    false => keep.place(c),
                }
            }
            if !bumped.is_empty() {
                let mut n = k + 1;
                loop {
                    let to = tracks::nth(p, kind, n);
                    if !p.tracks.at(to).locked {
                        let to_row = p.tracks.at(to).clips.order().row();
                        if !materialized.contains_key(&to_row)
                            && let Some(raw) = bulk_layer0.get(&to_row)
                        {
                            let ranges = shifted_index_ranges(Some(raw), removed_on.get(&to_row));
                            let nos =
                                materialize_row(p.tracks.at(to).clips, boundary_moved, &ranges);
                            materialized.insert(to_row, nos);
                        }
                        let entry = bumped_ids.entry(to_row).or_default();
                        for c in &bumped {
                            entry.insert(c.id.clone());
                        }
                        place_bumped(p, to, bumped);
                        break;
                    }
                    n += 1;
                }
            }
            k += 1;
        }
    }
}

pub(crate) fn settle(p: &mut Project, moved: &HashSet<String>) {
    if moved.is_empty() {
        return;
    }
    let mut bumped_ids: HashSet<String> = HashSet::new();
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let mut k = 0;
        while k < p.tracks_of(kind).len() {
            let ti = p.tracks_of(kind)[k];
            if p.tracks.at(ti).id == MAIN {
                k += 1;
                continue;
            }
            if p.tracks.at(ti).clips.is_disjoint() {
                k += 1;
                continue;
            }
            let mut keep = p.tracks.clips_mut(ti);
            keep.sort();
            if keep.view().is_disjoint() {
                k += 1;
                continue;
            }
            let take_at: Vec<usize> = {
                let view = keep.view();
                let mut idxs = view.overlapping_indices();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter(|&at| {
                        let id = view.at(at).id.as_str();
                        moved.contains(id) || bumped_ids.contains(id)
                    })
                    .collect()
            };
            let mut taken = Vec::with_capacity(take_at.len());
            for at in take_at.into_iter().rev() {
                taken.push(keep.remove(at));
            }
            let mut bumped = Vec::new();
            for c in taken.into_iter().rev() {
                match keep.view().any_within(c.start, c.end()) {
                    true => bumped.push(c),
                    false => keep.place(c),
                }
            }
            if !bumped.is_empty() {
                for c in &bumped {
                    bumped_ids.insert(c.id.clone());
                }
                let mut n = k + 1;
                loop {
                    let to = tracks::nth(p, kind, n);
                    if !p.tracks.at(to).locked {
                        place_bumped(p, to, bumped);
                        break;
                    }
                    n += 1;
                }
            }
            k += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Clip, ClipAudio, Cue, Settings, SubtitleTrack, Track};

    fn clip(id: &str, start: i64, duration: i64, audio: bool, link: Option<u32>) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration,
            source_in: 100,
            video: !audio,
            audio: audio.then(ClipAudio::default),
            enabled: true,
            link,
            ..Clip::default()
        }
    }

    #[test]
    fn follow_steps_matches_naive_follow_and_shift_after() {
        let mut p = Project::new(Settings::default());
        p.tracks = vec![
            Track {
                clips: vec![
                    clip("v1a", 0, 40, false, None),
                    clip("v1b", 80, 30, false, Some(1)),
                    clip("v1c", 200, 40, false, Some(2)),
                    clip("v1d", 400, 50, false, Some(3)),
                ]
                .into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                clips: vec![
                    clip("v2a", 10, 30, false, None),
                    clip("v2b", 100, 30, false, Some(1)),
                    clip("v2_overlap", 175, 40, false, None),
                    clip("v2c", 420, 40, false, Some(3)),
                ]
                .into(),
                ..Track::new("V2", TrackKind::Video)
            },
            Track {
                locked: true,
                clips: vec![clip("v3_locked", 0, 500, false, Some(2))].into(),
                ..Track::new("V3", TrackKind::Video)
            },
            Track::new("V4", TrackKind::Video),
            Track {
                clips: vec![
                    clip("a1_clamp", 15, 30, true, None),
                    clip("a1_del", 70, 20, true, None),
                    clip("a1b", 120, 25, true, Some(1)),
                    clip("a1c", 410, 40, true, Some(3)),
                ]
                .into(),
                layers: vec![
                    vec![
                        clip("a1_l1_del", 70, 10, true, None),
                        clip("a1_l1_bulk", 300, 20, true, None),
                    ]
                    .into(),
                ],
                ..Track::new("A1", TrackKind::Audio)
            },
        ]
        .into();
        p.subtitles = vec![SubtitleTrack {
            id: "S1".into(),
            cues: vec![
                Cue {
                    id: "q1".into(),
                    start: 70,
                    duration: 10,
                    ..Cue::default()
                },
                Cue {
                    id: "q2".into(),
                    start: 350,
                    duration: 20,
                    ..Cue::default()
                },
            ]
            .into(),
            ..SubtitleTrack::default()
        }]
        .into();

        let edits = [(80, -30), (160, 50)];
        let mut naive = p.clone();
        let main = main_index(&naive);
        let steps_n = Steps::new(&edits, naive.tracks.at(main).end());
        follow(&mut naive, |rider, x| {
            let gone = rider == Rider::Cue && steps_n.cut(x).is_some();
            (!gone).then(|| steps_n.place(x))
        });
        naive.tracks.clips_mut(main).shift_after(&edits);

        let mut fast = p;
        ripple(&mut fast, &edits);

        assert_eq!(fast.tracks, naive.tracks);
        assert_eq!(fast.subtitles, naive.subtitles);
    }

    #[test]
    fn settle_fast_bumps_linked_audio_and_keeps_untouched_clips_on_collision() {
        use vidcut_project::model::{Settings, Track};
        let mut p1 = Project::new(Settings::default());
        p1.tracks = vec![
            Track {
                clips: vec![clip("v1b", 200, 50, false, None)].into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                clips: vec![
                    clip("v2a", 50, 200, false, Some(1)),
                    clip("v2b", 260, 100, false, Some(2)),
                ]
                .into(),
                ..Track::new("V2", TrackKind::Video)
            },
            Track::new("A1", TrackKind::Audio),
            Track {
                clips: vec![
                    clip("a2a", 50, 200, true, Some(1)),
                    clip("a2b", 260, 100, true, Some(2)),
                ]
                .into(),
                ..Track::new("A2", TrackKind::Audio)
            },
        ]
        .into();
        let mut naive1 = p1.clone();
        let edits1 = [(100, -100)];
        let steps1 = Steps::new(&edits1, naive1.tracks.at(main_index(&naive1)).end());
        follow(&mut naive1, |_, x| Some(steps1.place(x)));
        naive1.tracks.clips_mut(0).shift_after(&edits1);
        ripple(&mut p1, &edits1);
        assert_eq!(p1.tracks, naive1.tracks);
        assert_eq!(p1.track("V3").unwrap().clips.at(0).id, "v2b");
        assert_eq!(p1.track("A3").unwrap().clips.at(0).id, "a2b");

        let mut p2 = Project::new(Settings::default());
        p2.tracks = vec![
            Track {
                clips: vec![clip("v1a", 100, 400, false, None)].into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                clips: vec![
                    clip("v2a", 60, 70, false, None),
                    clip("v2b", 140, 60, false, None),
                ]
                .into(),
                ..Track::new("V2", TrackKind::Video)
            },
            Track {
                clips: vec![
                    clip("u", 100, 80, false, None),
                    clip("m", 300, 50, false, None),
                ]
                .into(),
                ..Track::new("V3", TrackKind::Video)
            },
        ]
        .into();
        let mut naive2 = p2.clone();
        let edits2 = [(150, -50)];
        let steps2 = Steps::new(&edits2, naive2.tracks.at(main_index(&naive2)).end());
        follow(&mut naive2, |_, x| Some(steps2.place(x)));
        naive2.tracks.clips_mut(0).shift_after(&edits2);
        ripple(&mut p2, &edits2);
        assert_eq!(p2.tracks, naive2.tracks);
        assert_eq!(p2.tracks.at(2).clips.at(0).id, "u");
    }
}
