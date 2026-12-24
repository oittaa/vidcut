use super::{linked, locate, unlocked};
use crate::model::SheetId;
use crate::model::{ClipId, Project, Track, TrackKind, TrackView};
use std::borrow::Borrow;
use std::collections::HashSet;
use vidcut_base::error::{Error, Result};

pub fn last_of_kind(p: &Project, sheet_id: &SheetId, t: TrackView<'_>) -> bool {
    p.tracks_of(sheet_id, t.kind).len() < 2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackChange {
    pub clip: ClipId,
    pub kind: TrackKind,
    pub number: usize,
}

pub fn track_changes(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    by: i32,
    alone: bool,
) -> Result<Vec<TrackChange>> {
    let parts = match alone {
        true => linked::Parts {
            leads: ids.to_vec(),
            rest: Vec::new(),
        },
        false => linked::parts(p, sheet_id, ids),
    };
    if parts.leads.is_empty() {
        return Err(Error::usage("no clips to move"));
    }
    let mut going = Vec::new();
    for clip in parts.leads {
        going.push((clip, locate(p, sheet_id, clip)?.0, true));
    }
    for (clip, _) in parts.rest {
        if let Ok((ti, _)) = locate(p, sheet_id, clip) {
            going.push((clip, ti, false));
        }
    }
    let kinds = [TrackKind::Video, TrackKind::Audio].map(|k| (k, p.tracks_of(sheet_id, k)));
    let most = kinds.iter().map(|(_, rows)| rows.len()).max().unwrap_or(0);
    let far = by.unsigned_abs() as usize;
    if far > most {
        return Err(Error::usage(format!(
            "`by` is {by}: the clips can go {most} tracks up or down at most"
        )));
    }
    let mut changes = Vec::new();
    for (kind, rows) in kinds {
        let row = |ti: usize| rows.binary_search(&ti).ok();
        let lowest = going.iter().filter_map(|&(_, ti, _)| row(ti)).min();
        let down = far.min(lowest.unwrap_or(0));
        if by == 0 || (by < 0 && down == 0) {
            continue;
        }
        for &(clip, ti, lead) in &going {
            let Some(from) = row(ti) else { continue };
            let to = if by < 0 { from - down } else { from + far };
            let open = rows.get(to).map_or(Ok(()), |&ti| unlocked(p, sheet_id, ti));
            if lead {
                open?;
            } else if open.is_err() {
                continue;
            }
            changes.push(TrackChange {
                clip,
                kind,
                number: to + 1,
            });
        }
    }
    let named: HashSet<&ClipId> = ids.iter().collect();
    if !changes.iter().any(|c| named.contains(&c.clip)) {
        changes.clear();
    }
    Ok(changes)
}

pub fn denoise_latency_samples(sample_rate: u32) -> u32 {
    let wanted = (1024.0 * f64::from(sample_rate) / 48000.0).round() as u32;
    wanted.max(256).next_power_of_two() / 2
}

pub fn track_latency_samples<C>(t: &Track<C>, sample_rate: u32) -> u32 {
    if t.kind != TrackKind::Audio || !t.effects_in {
        return 0;
    }
    let mut total = 0u32;
    for ins in &t.inserts {
        if let crate::model::Insert::NoiseReduction(nr) = ins
            && nr.on
        {
            total = total.saturating_add(denoise_latency_samples(sample_rate));
        }
    }
    total
}

pub fn track_of_clip(
    p: &Project,
    sheet_id: &SheetId,
    id: crate::model::ClipId,
) -> Option<crate::model::TrackId> {
    let (t, _) = p.find_clip(sheet_id, id)?;
    Some(p.tracks(sheet_id).at(t).id)
}

pub fn leveler_reset_targets(
    p: &Project,
    sheet_id: &SheetId,
    clips: &[crate::model::ClipId],
) -> Vec<crate::model::ClipId> {
    clips
        .iter()
        .copied()
        .filter(|&id| {
            p.clip(sheet_id, id)
                .and_then(|c| c.clip.audio.as_ref())
                .is_some_and(|a| a.dialogue_leveler.is_some())
        })
        .collect()
}

pub fn media_usage(
    p: &Project,
    sheet_id: &SheetId,
) -> std::collections::HashMap<crate::model::MediaId, usize> {
    let mut counts = std::collections::HashMap::new();
    let mut seen_links: std::collections::HashSet<(u32, crate::model::MediaId)> =
        std::collections::HashSet::new();
    for track in p.tracks(sheet_id) {
        for clip in track.every_clip() {
            let Some(media) = clip.media() else {
                continue;
            };
            if let Some(link) = clip.link
                && !seen_links.insert((link, media))
            {
                continue;
            }
            *counts.entry(media).or_insert(0) += 1;
        }
    }
    counts
}

pub fn holes(p: &Project, sheet_id: &SheetId) -> Vec<(i64, i64)> {
    let mut spans: Vec<(i64, i64)> = p
        .tracks(sheet_id)
        .every_clip()
        .map(|c| (c.start, c.end()))
        .collect();
    spans.sort_unstable();
    let mut out = Vec::new();
    let mut reach: Option<i64> = None;
    for (a, b) in spans {
        if let Some(r) = reach
            && a > r
        {
            out.push((r, a));
        }
        reach = Some(reach.map_or(b, |r| r.max(b)));
    }
    out
}

pub fn unlocked_clips(
    p: &Project,
    sheet_id: &SheetId,
    clips: impl IntoIterator<Item: Borrow<crate::model::ClipId>>,
    at: Option<i64>,
) -> Vec<crate::model::ClipId> {
    clips
        .into_iter()
        .map(|id| *id.borrow())
        .filter(|&id| {
            p.find_clip(sheet_id, id).is_some_and(|(t, c)| {
                let clip = p.tracks(sheet_id).at(t).clips.at(c);
                !p.tracks(sheet_id).at(t).locked
                    && at.is_none_or(|at| clip.start < at && at < clip.end())
            })
        })
        .collect()
}

pub fn picture_track(
    p: &Project,
    sheet_id: &SheetId,
    clip: crate::model::ClipId,
) -> Option<crate::model::TrackId> {
    let id = track_of_clip(p, sheet_id, clip)?;
    p.tracks(sheet_id)
        .by_id(id)
        .filter(|t| t.kind == TrackKind::Video)
        .map(|t| t.id)
}

pub fn heard_files(
    p: &Project,
    sheet_id: &SheetId,
    heard: &[crate::model::TrackId],
    (a, b): (i64, i64),
    skip: &std::collections::HashSet<crate::model::MediaId>,
) -> Vec<crate::model::MediaId> {
    let mut out: Vec<crate::model::MediaId> = Vec::new();
    for t in p.tracks(sheet_id).iter().filter(|t| heard.contains(&t.id)) {
        for (layer, at, from, to) in crate::layers::showing(t) {
            let c = t.row(layer).expect("a layer of the track").at(at);
            let Some(sound) = &c.audio else {
                continue;
            };
            if let Some(media) = c.media()
                && c.enabled
                && !sound.muted
                && !c.is_block()
                && p.pooled(media).is_some()
                && to > a
                && from < b
                && !skip.contains(&media)
                && !out.contains(&media)
            {
                out.push(media);
            }
        }
    }
    out
}

pub fn pictured_selection(
    p: &Project,
    sheet_id: &SheetId,
    selection: impl IntoIterator<Item: Borrow<crate::model::ClipId>>,
) -> Vec<crate::model::ClipId> {
    selection
        .into_iter()
        .map(|id| *id.borrow())
        .filter(|&id| {
            p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
                crate::lookup::picture::takes_effects(&p.tracks(sheet_id).at(ti).clips.at(ci))
            })
        })
        .collect()
}

pub fn audio_selection(
    p: &Project,
    sheet_id: &SheetId,
    selection: impl IntoIterator<Item: Borrow<crate::model::ClipId>>,
) -> Vec<crate::model::ClipId> {
    selection
        .into_iter()
        .map(|id| *id.borrow())
        .filter(|&id| {
            p.find_clip(sheet_id, id)
                .is_some_and(|(ti, ci)| p.tracks(sheet_id).at(ti).clips[ci].audio.is_some())
        })
        .collect()
}

pub fn subtitle_frames(p: &Project, m: &crate::model::Media) -> i64 {
    ((m.info.duration - m.info.start_time).max(0.0) * p.fps().as_f64()).round() as i64
}

pub fn new_bin(p: &Project, bin: &str) -> String {
    (1..)
        .map(|n| {
            let name = format!("Bin {n}");
            if bin.is_empty() {
                name
            } else {
                format!("{bin}/{name}")
            }
        })
        .find(|b| !p.bins.contains(b))
        .unwrap_or_default()
}
