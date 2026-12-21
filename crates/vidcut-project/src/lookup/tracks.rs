use crate::model::SheetId;
use crate::model::{Project, Track, TrackKind, TrackView};

pub fn last_of_kind(p: &Project, sheet_id: &SheetId, t: TrackView<'_>) -> bool {
    p.tracks_of(sheet_id, t.kind).len() < 2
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
