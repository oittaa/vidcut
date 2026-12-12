use std::collections::HashSet;

use crate::model::{Clip, Project, TrackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Previous,
    Next,
    Above,
    Below,
}

fn of(p: &Project, kind: TrackKind) -> impl DoubleEndedIterator<Item = usize> + '_ {
    p.tracks
        .iter()
        .enumerate()
        .filter(move |(_, t)| t.kind == kind)
        .map(|(i, _)| i)
}

fn rows(p: &Project) -> Vec<usize> {
    of(p, TrackKind::Video)
        .rev()
        .chain(of(p, TrackKind::Audio))
        .collect()
}

fn numbered(p: &Project) -> Vec<usize> {
    let video: Vec<usize> = of(p, TrackKind::Video).collect();
    let audio: Vec<usize> = of(p, TrackKind::Audio).collect();
    (0..video.len().max(audio.len()))
        .flat_map(|k| video.get(k).into_iter().chain(audio.get(k)).copied())
        .collect()
}

fn gap(c: &Clip, at: i64) -> i64 {
    (c.start - at).max(at - c.end()).max(0)
}

fn over<'a>(p: &'a Project, rows: &[usize], ti: usize, from: &Clip, up: bool) -> Option<&'a Clip> {
    let kind = p.tracks.at(ti).kind;
    let kin: Vec<usize> = rows
        .iter()
        .copied()
        .filter(|&r| p.tracks.at(r).kind == kind)
        .collect();
    let at_row = kin.iter().position(|&r| r == ti)?;
    let order: Vec<usize> = match up {
        true => kin[..at_row].iter().rev().copied().collect(),
        false => kin[at_row + 1..].to_vec(),
    };
    let (start, end) = (from.start, from.end());
    order.into_iter().find_map(|r| {
        p.tracks
            .at(r)
            .clips
            .iter()
            .filter(|c| c.start < end && c.end() > start)
            .min_by_key(|c| c.start)
    })
}

pub fn clip_at_playhead(p: &Project, at: i64) -> Option<String> {
    rows(p).into_iter().find_map(|r| {
        let t = &p.tracks.at(r);
        if t.locked || !t.auto_select {
            return None;
        }
        t.clip_at(at).map(|i| t.clips[i].id.clone())
    })
}

pub fn clip_beside(
    p: &Project,
    chosen: &[String],
    at: i64,
    toward: Toward,
    across: bool,
    linked: bool,
) -> Option<String> {
    let (rows, numbered) = (rows(p), numbered(p));
    let all: Vec<(i64, usize, &Clip)> = numbered
        .iter()
        .enumerate()
        .flat_map(|(n, &t)| p.tracks.at(t).clips.iter().map(move |c| (c.start, n, c)))
        .collect();
    if chosen.is_empty() {
        let under = rows.iter().find_map(|&r| {
            let t = &p.tracks.at(r);
            t.clip_at(at).map(|i| t.clips[i].id.clone())
        });
        return under.or_else(|| {
            (all.iter())
                .min_by_key(|&&(s, n, c)| (gap(c, at), s, n))
                .map(|(_, _, c)| c.id.clone())
        });
    }
    let row_of = |n: usize| rows.iter().position(|&r| r == numbered[n]);
    let chosen: HashSet<&str> = chosen.iter().map(String::as_str).collect();
    let picked: Vec<&(i64, usize, &Clip)> = all
        .iter()
        .filter(|(_, _, c)| chosen.contains(c.id.as_str()))
        .collect();
    if let Toward::Above | Toward::Below = toward {
        let up = toward == Toward::Above;
        let first_of = |kind: TrackKind| {
            let of_kind = picked
                .iter()
                .filter(|(_, n, _)| p.tracks.at(numbered[*n]).kind == kind);
            match up {
                true => of_kind.min_by_key(|&&&(s, n, _)| (row_of(n), s)),
                false => of_kind.max_by_key(|&&&(s, n, _)| (row_of(n), s)),
            }
        };
        let kinds = match across && linked && !up {
            true => [TrackKind::Audio, TrackKind::Video],
            false => [TrackKind::Video, TrackKind::Audio],
        };
        let mut froms = kinds.into_iter().filter_map(first_of);
        let step = |&&(_, n, from): &&(i64, usize, &Clip)| over(p, &rows, numbered[n], from, up);
        let found = match across {
            true => froms.find_map(step),
            false => froms.next().and_then(step),
        };
        return found.map(|c| c.id.clone());
    }
    let &&(start, n, from) = match toward {
        Toward::Previous => picked.iter().min_by_key(|&&&(s, n, _)| (s, n)),
        _ => picked.iter().max_by_key(|&&&(s, n, _)| (s, n)),
    }?;
    let track = &p.tracks.at(numbered[n]);
    let ci = track.index_of(&from.id)?;
    let found = match toward {
        Toward::Previous => ci.checked_sub(1).map(|i| &track.clips[i]).or_else(|| {
            across
                .then_some(&all)?
                .iter()
                .filter(|&&(s, m, _)| (s, m) < (start, n))
                .max_by_key(|&&(s, m, _)| (s, m))
                .map(|&(_, _, c)| c)
        }),
        _ => track.clips.get(ci + 1).or_else(|| {
            across
                .then_some(&all)?
                .iter()
                .filter(|&&(s, m, _)| (s, m) > (start, n))
                .min_by_key(|&&(s, m, _)| (s, m))
                .map(|&(_, _, c)| c)
        }),
    };
    found.map(|c| c.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;
    use crate::shared::SharedVec;
    use crate::test_support::Fixture;

    #[test]
    fn at_the_end_of_its_track_the_next_clip_is_the_one_that_starts_next() {
        let mut f = Fixture::new(&[(20.0, true)]);
        f.append("m1", 0, 10);
        let mut p = f.editor.project().clone();
        let of = |k: TrackKind| p.tracks.iter().find(|t| t.kind == k).unwrap().clips[0].clone();
        let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
        let make = |name: &str, first: i64, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
            let mut t = Track::new(name, kind);
            let clips = spans.iter().map(|&(s, e)| Clip {
                id: format!("c{}", first + s),
                start: s,
                duration: e - s,
                ..from.clone()
            });
            t.clips = SharedVec::from_vec(clips.collect());
            t
        };
        let v1 = [(0, 40), (140, 190), (190, 240)];
        p.tracks = crate::model::Tracks::from(vec![
            make("V1", 1000, TrackKind::Video, &v, &v1),
            make("V2", 2000, TrackKind::Video, &v, &[(30, 70), (196, 240)]),
            make("A1", 3000, TrackKind::Audio, &a, &v1),
        ]);
        let next = |id: &str| clip_beside(&p, &[id.to_string()], 0, Toward::Next, true, false);
        assert_eq!(next("c1140").as_deref(), Some("c1190"));
        assert_eq!(next("c1190").as_deref(), Some("c3190"));
        assert_eq!(next("c3190").as_deref(), Some("c2196"));
        assert_eq!(next("c2196"), None);
    }

    #[test]
    fn clip_at_playhead_picks_highest_unlocked_auto_select_track() {
        let mut f = Fixture::new(&[(20.0, true)]);
        f.append("m1", 0, 10);
        let mut p = f.editor.project().clone();
        let of = |k: TrackKind| p.tracks.iter().find(|t| t.kind == k).unwrap().clips[0].clone();
        let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
        let make = |name: &str, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
            let mut t = Track::new(name, kind);
            let clips = spans.iter().map(|&(s, e)| Clip {
                id: format!("{name}@{s}"),
                start: s,
                duration: e - s,
                ..from.clone()
            });
            t.clips = SharedVec::from_vec(clips.collect());
            t
        };
        p.tracks = crate::model::Tracks::from(vec![
            make("V1", TrackKind::Video, &v, &[(0, 40)]),
            make("V2", TrackKind::Video, &v, &[(10, 30)]),
            make("A1", TrackKind::Audio, &a, &[(0, 40)]),
        ]);
        assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("V2@10"));
        assert_eq!(clip_at_playhead(&p, 5).as_deref(), Some("V1@0"));
        assert_eq!(clip_at_playhead(&p, 50), None);
        p.tracks.head_mut(1).auto_select = false;
        assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("V1@0"));
        p.tracks.head_mut(0).locked = true;
        assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("A1@0"));
    }
}
