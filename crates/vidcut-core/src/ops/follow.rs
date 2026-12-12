use std::collections::{HashMap, HashSet};

use crate::model::{Clip, Project, TrackKind};

use super::{MAIN, linked, tracks};

pub(crate) struct Before {
    main: Vec<Clip>,
    ids: HashSet<String>,
}

impl Before {
    pub(crate) fn main_clip(&self, id: &str) -> Option<&Clip> {
        self.main.iter().find(|c| c.id == id)
    }

    pub(crate) fn of(p: &Project) -> Self {
        Self {
            main: p.track(MAIN).map(|t| t.clips.to_vec()).unwrap_or_default(),
            ids: p
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                .collect(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Edit<'a> {
    pub created: &'a [String],
    pub placed: &'a [String],
    pub kept: &'a [(i64, i64)],
    pub trimmed: Option<&'a str>,
    pub replaced: Option<(i64, i64)>,
}

struct Mapper<'a> {
    before: &'a Before,
    all: HashMap<&'a str, &'a Clip>,
    main: HashMap<&'a str, &'a Clip>,
    parts: Vec<&'a Clip>,
    edit: &'a Edit<'a>,
}

impl Mapper<'_> {
    fn successor(&self, c: &Clip, u: i64) -> Option<&Clip> {
        let shows = |n: &Clip| {
            n.media == c.media
                && n.generator == c.generator
                && n.compound == c.compound
                && n.adjustment == c.adjustment
                && c.in_step(n)
                && n.content_at(n.start) <= u
                && u < n.content_at(n.end())
        };
        if let Some(n) = self.all.get(c.id.as_str())
            && shows(n)
        {
            return Some(n);
        }
        self.parts.iter().copied().find(|n| {
            shows(n)
                && n.content_at(n.start) >= c.content_at(c.start)
                && n.content_at(n.end()) <= c.content_at(c.end())
        })
    }

    fn closed(&self, i: usize) -> Option<i64> {
        let main = &self.before.main;
        let c = &main[i];
        if let Some(n) = main.get(i + 1)
            && let Some(now) = self.main.get(n.id.as_str())
        {
            return Some(now.start - (n.start - c.end()));
        }
        main[..i]
            .iter()
            .rev()
            .find_map(|q| self.main.get(q.id.as_str()).map(|now| (q, now)))
            .map(|(q, now)| now.end() + (c.start - q.end()))
    }

    fn map(&self, x: i64, own: &str) -> Option<i64> {
        if self.edit.kept.iter().any(|&(a, b)| a <= x && x < b) {
            return Some(x);
        }
        if let Some((new_end, old_end)) = self.edit.replaced
            && x >= old_end
        {
            return Some(x + new_end - old_end);
        }
        let main = &self.before.main;
        let i = main.partition_point(|c| c.start <= x);
        if i > 0 && x < main[i - 1].end() {
            let c = &main[i - 1];
            if c.id == own {
                return Some(
                    main[..i - 1]
                        .iter()
                        .rev()
                        .find_map(|q| self.main.get(q.id.as_str()).map(|now| (q, now)))
                        .map_or(x, |(q, now)| now.end() + (x - q.end())),
                );
            }
            let u = c.content_at(x);
            if let Some(n) = self.successor(c, u) {
                return Some(n.start + (u - n.content_at(n.start)));
            }
            if let Some(n) = self.all.get(c.id.as_str()) {
                if u < n.content_at(n.start) {
                    return Some(n.start);
                }
                if self.edit.trimmed == Some(c.id.as_str()) {
                    return None;
                }
            }
            return Some(self.closed(i - 1).unwrap_or(x));
        }
        if let Some(n) = main.get(i)
            && let Some(now) = self.main.get(n.id.as_str())
        {
            return Some(now.start - (n.start - x));
        }
        if i > 0
            && let Some(now) = self.main.get(main[i - 1].id.as_str())
        {
            return Some(now.end() + (x - main[i - 1].end()));
        }
        Some(x)
    }
}

pub(crate) fn follow(p: &mut Project, before: &Before, edit: &Edit<'_>) {
    let Some(main_index) = p.track_index(MAIN) else {
        return;
    };
    let snapshot = p.tracks.clone();
    let all: HashMap<&str, &Clip> = snapshot
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| (c.id.as_str(), c)))
        .collect();
    let mapper = Mapper {
        before,
        main: snapshot
            .at(main_index)
            .clips
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect(),
        parts: all
            .values()
            .copied()
            .filter(|c| !before.ids.contains(&c.id) && !edit.created.contains(&c.id))
            .collect(),
        all,
        edit,
    };
    let mut leads: HashMap<u32, Vec<&Clip>> = HashMap::new();
    for b in &before.main {
        if let Some(l) = b.link {
            leads.entry(l).or_default().push(b);
        }
    }
    let shift = |c: &Clip| {
        let lead = linked::lead_of(c, std::slice::from_ref(leads.get(&c.link?)?))?;
        Some(mapper.main.get(lead.id.as_str())?.start - lead.start)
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
            if edit.placed.contains(&c.id) {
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
        super::split_at(p, ti, at);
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
                let mut kept = keep.view().into_iter();
                if kept.any(|o| o.start < c.end() && c.start < o.end()) {
                    bumped.push(c);
                } else {
                    keep.place(c);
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
