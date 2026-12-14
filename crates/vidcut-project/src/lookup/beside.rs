use std::collections::HashSet;

use crate::model::{ClipRef, Project, TrackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Previous,
    Next,
    Above,
    Below,
}

pub(crate) fn of(p: &Project, kind: TrackKind) -> impl DoubleEndedIterator<Item = usize> + '_ {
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

fn gap(c: ClipRef<'_>, at: i64) -> i64 {
    (c.start - at).max(at - c.end()).max(0)
}

fn over<'a>(
    p: &'a Project,
    rows: &[usize],
    ti: usize,
    from: ClipRef<'_>,
    up: bool,
) -> Option<ClipRef<'a>> {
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
        t.clip_at(at).map(|i| t.clips.at(i).id.clone())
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
    let all: Vec<(i64, usize, ClipRef<'_>)> = numbered
        .iter()
        .enumerate()
        .flat_map(|(n, &t)| p.tracks.at(t).clips.iter().map(move |c| (c.start, n, c)))
        .collect();
    if chosen.is_empty() {
        let under = rows.iter().find_map(|&r| {
            let t = &p.tracks.at(r);
            t.clip_at(at).map(|i| t.clips.at(i).id.clone())
        });
        return under.or_else(|| {
            (all.iter())
                .min_by_key(|&&(s, n, c)| (gap(c, at), s, n))
                .map(|(_, _, c)| c.id.clone())
        });
    }
    let row_of = |n: usize| rows.iter().position(|&r| r == numbered[n]);
    let chosen: HashSet<&str> = chosen.iter().map(String::as_str).collect();
    let picked: Vec<&(i64, usize, ClipRef<'_>)> = all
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
        let step =
            |&&(_, n, from): &&(i64, usize, ClipRef<'_>)| over(p, &rows, numbered[n], from, up);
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
    let ci = track.index_of(from.id)?;
    let found = match toward {
        Toward::Previous => ci.checked_sub(1).map(|i| track.clips.at(i)).or_else(|| {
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
