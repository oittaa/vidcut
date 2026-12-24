use crate::model::SheetId;
use std::collections::HashSet;

use crate::model::{Clip, ClipId, Project, Timed, TrackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Previous,
    Next,
    Above,
    Below,
}

pub(crate) fn of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    kind: TrackKind,
) -> impl DoubleEndedIterator<Item = usize> + use<'a> {
    p.tracks(sheet_id)
        .iter()
        .enumerate()
        .filter(move |(_, t)| t.kind == kind)
        .map(|(i, _)| i)
}

fn rows(p: &Project, sheet_id: &SheetId) -> Vec<usize> {
    of(p, sheet_id, TrackKind::Video)
        .rev()
        .chain(of(p, sheet_id, TrackKind::Audio))
        .collect()
}

fn numbered(p: &Project, sheet_id: &SheetId) -> Vec<usize> {
    let video: Vec<usize> = of(p, sheet_id, TrackKind::Video).collect();
    let audio: Vec<usize> = of(p, sheet_id, TrackKind::Audio).collect();
    (0..video.len().max(audio.len()))
        .flat_map(|k| video.get(k).into_iter().chain(audio.get(k)).copied())
        .collect()
}

fn gap(c: Timed<&Clip>, at: i64) -> i64 {
    (c.start - at).max(at - c.end()).max(0)
}

fn over<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    rows: &[usize],
    ti: usize,
    from: Timed<&Clip>,
    up: bool,
) -> Option<Timed<&'a Clip>> {
    let kind = p.tracks(sheet_id).at(ti).kind;
    let kin: Vec<usize> = rows
        .iter()
        .copied()
        .filter(|&r| p.tracks(sheet_id).at(r).kind == kind)
        .collect();
    let at_row = kin.iter().position(|&r| r == ti)?;
    let order: Vec<usize> = match up {
        true => kin[..at_row].iter().rev().copied().collect(),
        false => kin[at_row + 1..].to_vec(),
    };
    let (start, end) = (from.start, from.end());
    order.into_iter().find_map(|r| {
        p.tracks(sheet_id)
            .at(r)
            .clips
            .iter()
            .filter(|c| c.start < end && c.end() > start)
            .min_by_key(|c| c.start)
    })
}

pub fn clip_at_playhead(p: &Project, sheet_id: &SheetId, at: i64) -> Option<ClipId> {
    rows(p, sheet_id).into_iter().find_map(|r| {
        let t = &p.tracks(sheet_id).at(r);
        if t.locked || !t.auto_select {
            return None;
        }
        t.clip_at(at).map(|i| t.clips[i].id)
    })
}

pub fn clips_between(
    p: &Project,
    sheet_id: &SheetId,
    from: ClipId,
    to: ClipId,
    overlapping: bool,
) -> Option<Vec<ClipId>> {
    let tracks = p.tracks(sheet_id);
    let ends = [p.find_clip(sheet_id, from)?, p.find_clip(sheet_id, to)?];
    let clips = ends.map(|(ti, ci)| tracks.at(ti).clips.at(ci));
    let start = clips.iter().map(|c| c.start).min()?;
    let end = clips.iter().map(|c| c.end()).max()?;
    let rows = rows(p, sheet_id);
    let [a, b] = ends.map(|(ti, _)| rows.iter().position(|&r| r == ti));
    let (a, b) = (a?, b?);
    let between = rows[a.min(b)..=a.max(b)]
        .iter()
        .flat_map(|&r| tracks.at(r).clips.within(start, end))
        .filter(|c| overlapping || c.start >= start)
        .map(|c| c.id)
        .filter(|&id| id != from);
    Some(between.chain([from]).collect())
}

pub fn clip_beside(
    p: &Project,
    sheet_id: &SheetId,
    chosen: &[ClipId],
    at: i64,
    toward: Toward,
    across: bool,
    linked: bool,
) -> Option<ClipId> {
    let (rows, numbered) = (rows(p, sheet_id), numbered(p, sheet_id));
    let all: Vec<(i64, usize, Timed<&Clip>)> = numbered
        .iter()
        .enumerate()
        .flat_map(|(n, &t)| {
            p.tracks(sheet_id)
                .at(t)
                .clips
                .iter()
                .map(move |c| (c.start, n, c))
        })
        .collect();
    if chosen.is_empty() {
        let under = rows.iter().find_map(|&r| {
            let t = &p.tracks(sheet_id).at(r);
            t.clip_at(at).map(|i| t.clips[i].id)
        });
        return under.or_else(|| {
            (all.iter())
                .min_by_key(|&&(s, n, c)| (gap(c, at), s, n))
                .map(|(_, _, c)| c.id)
        });
    }
    let row_of = |n: usize| rows.iter().position(|&r| r == numbered[n]);
    let chosen: HashSet<ClipId> = chosen.iter().copied().collect();
    let picked: Vec<&(i64, usize, Timed<&Clip>)> = all
        .iter()
        .filter(|(_, _, c)| chosen.contains(&c.id))
        .collect();
    if let Toward::Above | Toward::Below = toward {
        let up = toward == Toward::Above;
        let first_of = |kind: TrackKind| {
            let of_kind = picked
                .iter()
                .filter(|(_, n, _)| p.tracks(sheet_id).at(numbered[*n]).kind == kind);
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
        let step = |&&(_, n, from): &&(i64, usize, Timed<&Clip>)| {
            over(p, sheet_id, &rows, numbered[n], from, up)
        };
        let found = match across {
            true => froms.find_map(step),
            false => froms.next().and_then(step),
        };
        return found.map(|c| c.id);
    }
    let &&(start, n, from) = match toward {
        Toward::Previous => picked.iter().min_by_key(|&&&(s, n, _)| (s, n)),
        _ => picked.iter().max_by_key(|&&&(s, n, _)| (s, n)),
    }?;
    let track = &p.tracks(sheet_id).at(numbered[n]);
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
    found.map(|c| c.id)
}
