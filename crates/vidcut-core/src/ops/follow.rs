use std::collections::{HashMap, HashSet};

use crate::model::{Clip, Clips, Project, TrackKind, Tracks};

use super::{MAIN, linked, tracks};

pub(crate) struct Before {
    tracks: Tracks,
    main: Option<usize>,
}

impl Before {
    pub(crate) fn of(p: &Project) -> Self {
        Self {
            tracks: p.tracks.clone(),
            main: p.track_index(MAIN),
        }
    }

    fn main(&self) -> Option<Clips<'_>> {
        Some(self.tracks.at(self.main?).clips)
    }

    pub(crate) fn main_clip(&self, id: &str) -> Option<&Clip> {
        self.tracks.at(self.main?).clip(id)
    }
}

#[derive(Default)]
pub(crate) struct Edit<'a> {
    pub created: &'a [String],
    pub placed: &'a [String],
    pub kept: &'a [(i64, i64)],
    pub trimmed: &'a [String],
    pub replaced: Option<(i64, i64)>,
}

type Content<'a> = (&'a str, Option<&'a str>);

fn content(c: &Clip) -> Content<'_> {
    (&c.media, c.compound.as_deref())
}

#[derive(Default)]
struct Parts<'a>(HashMap<Content<'a>, Vec<(&'a Clip, i64)>>);

impl<'a> Parts<'a> {
    fn of(clips: impl Iterator<Item = &'a Clip>) -> Self {
        let mut by: HashMap<Content<'a>, Vec<(&'a Clip, i64)>> = HashMap::new();
        for c in clips {
            by.entry(content(c)).or_default().push((c, 0));
        }
        for parts in by.values_mut() {
            parts.sort_by_key(|(c, _)| c.content_at(c.start));
            let mut reach = i64::MIN;
            for (c, to) in parts {
                reach = reach.max(c.content_at(c.end()));
                *to = reach;
            }
        }
        Self(by)
    }

    fn showing<'b>(&'b self, c: &'b Clip, u: i64) -> impl Iterator<Item = &'b Clip> {
        let parts = self.0.get(&content(c)).map_or(&[][..], Vec::as_slice);
        let after = parts.partition_point(|(n, _)| n.content_at(n.start) <= u);
        let near = parts[..after].iter().rev();
        near.take_while(move |(_, reach)| *reach > u)
            .map(|&(n, _)| n)
    }
}

struct Mapper<'a> {
    was: Clips<'a>,
    stays: Vec<Option<usize>>,
    now: &'a Tracks,
    main: usize,
    parts: Parts<'a>,
    kept: Vec<(i64, i64)>,
    trimmed: HashSet<&'a str>,
    replaced: Option<(i64, i64)>,
}

impl Mapper<'_> {
    fn on_main(&self, id: &str) -> Option<&Clip> {
        self.now.at(self.main).clip(id)
    }

    fn successor<'b>(&'b self, c: &'b Clip, u: i64) -> Option<&'b Clip> {
        let shows = |n: &Clip| {
            n.media == c.media
                && n.generator == c.generator
                && n.compound == c.compound
                && n.adjustment == c.adjustment
                && c.in_step(n)
                && n.content_at(n.start) <= u
                && u < n.content_at(n.end())
        };
        if let Some(n) = self.now.low_clip(&c.id)
            && shows(n)
        {
            return Some(n);
        }
        self.parts.showing(c, u).find(|n| {
            shows(n)
                && n.content_at(n.start) >= c.content_at(c.start)
                && n.content_at(n.end()) <= c.content_at(c.end())
        })
    }

    fn stayed(&self, i: usize) -> Option<(&Clip, &Clip)> {
        let was = self.was.at(self.stays[i]?);
        Some((was, self.on_main(&was.id)?))
    }

    fn closed(&self, i: usize) -> Option<i64> {
        let c = self.was.at(i);
        if let Some(n) = self.was.get(i + 1)
            && let Some(now) = self.on_main(&n.id)
        {
            return Some(now.start - (n.start - c.end()));
        }
        self.stayed(i)
            .map(|(q, now)| now.end() + (c.start - q.end()))
    }

    fn map(&self, x: i64, own: &str) -> Option<i64> {
        let kept = self.kept.partition_point(|&(a, _)| a <= x).checked_sub(1);
        if kept.is_some_and(|k| x < self.kept[k].1) {
            return Some(x);
        }
        if let Some((new_end, old_end)) = self.replaced
            && x >= old_end
        {
            return Some(x + new_end - old_end);
        }
        let i = self.was.partition_point(|c| c.start <= x);
        if let Some(c) = i.checked_sub(1).map(|k| self.was.at(k))
            && x < c.end()
        {
            if c.id == own {
                let stayed = self.stayed(i - 1);
                return Some(stayed.map_or(x, |(q, now)| now.end() + (x - q.end())));
            }
            let u = c.content_at(x);
            if let Some(n) = self.successor(c, u) {
                return Some(n.start + (u - n.content_at(n.start)));
            }
            if let Some(n) = self.now.low_clip(&c.id) {
                if u < n.content_at(n.start) {
                    return Some(n.start);
                }
                if self.trimmed.contains(c.id.as_str()) {
                    return None;
                }
            }
            return Some(self.closed(i - 1).unwrap_or(x));
        }
        if let Some(n) = self.was.get(i)
            && let Some(now) = self.on_main(&n.id)
        {
            return Some(now.start - (n.start - x));
        }
        if let Some(last) = i.checked_sub(1).map(|k| self.was.at(k))
            && let Some(now) = self.on_main(&last.id)
        {
            return Some(now.end() + (x - last.end()));
        }
        Some(x)
    }
}

pub(crate) fn follow(p: &mut Project, before: &Before, edit: &Edit<'_>) {
    let Some(main_index) = p.track_index(MAIN) else {
        return;
    };
    let now = p.tracks.clone();
    let Some(was) = before.main() else {
        return;
    };
    let on_main = |c: &Clip| now.at(main_index).clip(&c.id);
    let mut stays = Vec::with_capacity(was.len());
    let mut leads: HashMap<u32, Vec<&Clip>> = HashMap::new();
    let mut last = None;
    for (i, b) in was.iter().enumerate() {
        stays.push(last);
        if on_main(b).is_some() {
            last = Some(i);
        }
        if let Some(l) = b.link {
            leads.entry(l).or_default().push(b);
        }
    }
    let shift = |c: &Clip| {
        let lead = linked::lead_of(c, std::slice::from_ref(leads.get(&c.link?)?))?;
        Some(on_main(lead)?.start - lead.start)
    };
    let created: HashSet<&str> = edit.created.iter().map(String::as_str).collect();
    let placed: HashSet<&str> = edit.placed.iter().map(String::as_str).collect();
    let new =
        |c: &&Clip| before.tracks.low_clip(&c.id).is_none() && !created.contains(c.id.as_str());
    let mapper = Mapper {
        was,
        stays,
        main: main_index,
        parts: Parts::of(now.iter().flat_map(|t| t.clips).filter(new)),
        now: &now,
        kept: super::merged(edit.kept.to_vec()),
        trimmed: edit.trimmed.iter().map(String::as_str).collect(),
        replaced: edit.replaced,
    };
    let mut moved = HashSet::new();
    let mut landings = Vec::new();
    for ti in 0..p.tracks.len() {
        let t = p.tracks.at(ti);
        if ti == main_index || t.locked {
            continue;
        }
        let mut gone = HashSet::new();
        let (new_end, old_end) = edit.replaced.unwrap_or_default();
        if new_end < old_end
            && let Some(first) = (t.clips).get(t.clips.partition_point(|c| c.start < old_end))
        {
            landings.push((ti, first.start + new_end - old_end));
        }
        let mut starts = Vec::new();
        for (ci, c) in t.clips.iter().enumerate() {
            if placed.contains(c.id.as_str()) {
                continue;
            }
            if let Some(d) = shift(c) {
                if d != 0 {
                    starts.push((ci, (c.start + d).max(0)));
                    moved.insert(c.id.clone());
                }
                continue;
            }
            if (new_end..old_end).contains(&c.start) {
                if t.kind == TrackKind::Video {
                    gone.insert(c.id.clone());
                }
                continue;
            }
            match mapper.map(c.start, &c.id) {
                Some(x) if x != c.start => {
                    starts.push((ci, x.max(0)));
                    moved.insert(c.id.clone());
                }
                Some(_) => {}
                None => {
                    gone.insert(c.id.clone());
                }
            }
        }
        for (ci, start) in starts {
            p.tracks.clip_mut(ti, ci).start = start;
        }
        p.tracks.clips_mut(ti).retain(|c| !gone.contains(&c.id));
        for k in 1..=p.tracks.at(ti).layers.len() {
            let mut layer = p.tracks.row_mut(ti, k);
            layer.retain(|c| mapper.map(c.start, &c.id).is_some());
            let now = |c: &Clip| mapper.map(c.start, &c.id).map_or(c.start, |x| x.max(0));
            layer.each(|c| now(c) != c.start, |c| c.start = now(c));
        }
        p.tracks.track_mut(ti).drop_empty_layers();
    }
    for (ti, at) in landings {
        let clips = p.tracks.at(ti).clips;
        let over = clips.placed().position(|c| c.start < at && at < c.end());
        if let Some(ci) = over {
            super::split_one(p, (ti, ci), at);
        }
        p.tracks
            .clips_mut(ti)
            .retain(|c| c.start < at || moved.contains(&c.id));
    }
    super::subtitles::remap(p, |x| mapper.map(x, ""));
    if let Some((new_end, old_end)) = edit.replaced {
        move_later_markers(p, new_end, old_end);
    }
    settle(p, &moved);
}

fn move_later_markers(p: &mut Project, new_end: i64, old_end: i64) {
    let (mut later, mut stayed): (Vec<_>, Vec<_>) = std::mem::take(&mut p.markers)
        .into_iter()
        .partition(|m| m.at >= old_end);
    for m in &mut later {
        m.at += new_end - old_end;
    }
    let landed: HashSet<i64> = later.iter().map(|m| m.at).collect();
    stayed.retain(|m| !landed.contains(&m.at));
    stayed.append(&mut later);
    stayed.sort_by_key(|m| m.at);
    p.markers = stayed;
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
