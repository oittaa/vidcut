use std::collections::{BTreeMap, HashMap, HashSet};

use vidcut_project::model::{Clip, MAIN, Project, TrackKind};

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
    follow(p, |rider, x| {
        let gone = rider == Rider::Cue && steps.cut(x).is_some();
        (!gone).then(|| steps.place(x))
    });
    p.tracks.clips_mut(main).shift_after(edits);
}

pub(super) fn follow(p: &mut Project, place: impl Fn(Rider, i64) -> Option<i64>) {
    let moved = carry(p, place);
    settle(p, &moved);
}

pub(super) fn rows(p: &mut Project, edits: &BTreeMap<usize, Vec<(i64, i64)>>) {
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
    leads: HashMap<u32, (usize, Vec<&'a Clip>)>,
}

impl<'a> Homes<'a> {
    fn new(p: &'a Project) -> Self {
        let main = main_index(p);
        let mut rows = vec![main];
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let others = p.tracks_of(kind).into_iter();
            rows.extend(others.filter(|&ti| ti != main && !p.tracks.at(ti).locked));
        }
        let mut leads: HashMap<u32, (usize, Vec<&Clip>)> = HashMap::new();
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

    fn of(&self, ti: usize, c: &Clip) -> (usize, i64) {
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
            Some(start) if start >= 0 => {
                let c = p.tracks.at(ti).clips.placed_at(ci).expect("clip");
                moved.insert(p.tracks.at(ti).clips.at(ci).id.clone());
                p.tracks.clips_mut(ti).slide_at(ci, start - c.start);
            }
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
            let now = |c: &Clip| place(Rider::Sound, c.start).unwrap_or(c.start);
            layer.each(|c| now(c) != c.start, |c| c.start = now(c));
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
            .retain(|c| c.start < at || moved.contains(&c.id));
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

pub(crate) fn settle(p: &mut Project, moved: &HashSet<String>) {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let mut k = 0;
        while k < p.tracks_of(kind).len() {
            let ti = p.tracks_of(kind)[k];
            if p.tracks.at(ti).id == MAIN {
                k += 1;
                continue;
            }
            let mut keep = p.tracks.clips_mut(ti);
            keep.sort();
            let overlaps = keep
                .view()
                .placed()
                .zip(keep.view().placed().skip(1))
                .any(|(a, b)| a.end() > b.start);
            if !overlaps {
                k += 1;
                continue;
            }
            let mut bumped = Vec::new();
            for c in keep.take_if(|c| moved.contains(&c.id)) {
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
                        p.tracks.clips_mut(to).extend(bumped);
                        p.tracks.clips_mut(to).sort();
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
    use vidcut_project::model::{Settings, Track};

    fn clip(id: &str, start: i64, duration: i64) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration,
            enabled: true,
            ..Clip::default()
        }
    }

    #[test]
    fn settle_keeps_non_overlapping_clips_and_bumps_overlaps_to_next_track() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("T".into(), String::new());
        p.add_timeline(tl);
        p.tracks.push(Track {
            clips: vec![clip("v2a", 0, 10), clip("v2b", 10, 10), clip("v2c", 15, 10)].into(),
            ..Track::new("V2", TrackKind::Video)
        });
        let moved: HashSet<String> = ["v2b".into(), "v2c".into()].into_iter().collect();
        settle(&mut p, &moved);
        let v2: Vec<&str> = p.tracks.at(1).clips.iter().map(|c| c.id.as_str()).collect();
        let v3: Vec<&str> = p.tracks.at(2).clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(v2, vec!["v2a", "v2b"]);
        assert_eq!(v3, vec!["v2c"]);

        let stayed: HashSet<String> = ["v2a".into()].into_iter().collect();
        settle(&mut p, &stayed);
        let v2_after: Vec<&str> = p.tracks.at(1).clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(v2_after, vec!["v2a", "v2b"]);
    }
}
