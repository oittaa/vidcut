use crate::model::SheetId;
use crate::model::{
    Clip, Cue, Played, Project, SubtitleStyle, SubtitleTrack, Timed, TimelineId, TrackKind, Tracks,
};
use crate::nesting::{end_of, is_nested};
use crate::time::Rational;
use vidcut_base::error::{Error, Result};

pub fn placeable(p: &Project, id: TimelineId) -> Result<i64> {
    let t = p
        .find_timeline(id)
        .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
    let k = Played::Timeline(t);
    if p.open_id() == Some(id) {
        return Err(Error::invalid(format!("{} cannot go into itself", t.name)));
    }
    let open = super::compound::open_ids(p);
    let seq = super::compound::open_sequence_ids(p);
    if super::compound::holds_compound(p, id, &open, &seq) {
        return Err(Error::invalid(format!(
            "{} holds this timeline: it cannot go into it",
            t.name
        )));
    }
    let (a, b) = span(k);
    if end_of(k.contents().tracks) < 1 {
        return Err(Error::invalid(format!("{} is empty", t.name)));
    }
    if a >= b {
        return Err(Error::invalid(format!(
            "the In of {} is past its end",
            t.name
        )));
    }
    let (a, b) = super::compound::host_span(p, k, (a, b));
    let frames = b - a;
    if frames < 1 {
        return Err(Error::invalid(format!(
            "{} is shorter than one timeline frame",
            t.name
        )));
    }
    Ok(frames)
}

pub fn span<'a>(k: impl Into<Played<'a>>) -> (i64, i64) {
    let k = k.into();
    let end = end_of(k.contents().tracks);
    let m = &k.sheet().marks;
    (
        m.mark_in.unwrap_or(0).min(end),
        m.mark_out.unwrap_or(end).min(end),
    )
}

pub fn map_cue(cue: &Cue, c: Timed<&Clip>) -> Option<Cue> {
    let (lo, hi) = (cue.start, cue.end());
    if hi <= lo {
        return None;
    }
    let mut y = cue.clone();
    if c.speed.is_some() {
        let (k0, k1) = crate::pace::shown_between(&c, lo, hi)?;
        let speed = c.pace().rate(0);
        let walked = c.source_at(c.start + k0) - cue.start;
        y.start = c.start + k0;
        y.duration = (k1 - k0).max(1);
        if walked != 0 {
            y.move_keys(-walked);
        }
        let times = cue.times();
        if !times.is_empty() {
            let scaled: Vec<i64> = if speed.abs() > 0.0 {
                times
                    .iter()
                    .map(|&w| ((w - walked) as f64 / speed.abs()).round() as i64)
                    .collect()
            } else {
                times.iter().map(|&w| w - walked).collect()
            };
            let kept = super::subtitles::clamped(&scaled, 0, y.duration);
            y.words = super::subtitles::store_times(&kept, &cue.words);
        }
        return Some(y);
    }
    let (first, last) = (c.source_in, c.source_in + c.duration);
    let (s, e) = (lo.max(first), hi.min(last));
    if e <= s {
        return None;
    }
    let trim = s - cue.start;
    if trim != 0 {
        y.move_keys(-trim);
    }
    y.start = c.start + s - first;
    y.duration = e - s;
    let times = cue.times();
    if !times.is_empty() {
        let kept = super::subtitles::clamped(&times, trim, y.duration);
        y.words = super::subtitles::store_times(&kept, &cue.words);
    }
    Some(y)
}

fn baked_cue(p: &Project, cue: &Cue, style: &SubtitleStyle) -> Cue {
    let mut out = cue.clone();
    out.color = p.speakers.color_of(&out);
    let merged = style.for_cue(out.style.as_ref());
    out.style = (!merged.is_empty()).then_some(merged);
    out
}

fn collect_subtitles(
    p: &Project,
    tracks: &Tracks,
    fps: Rational,
    depth: usize,
    out: &mut Vec<Cue>,
) {
    if depth == 0 {
        return;
    }
    for t in tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
    {
        for c in t.clips.iter().filter(|c| c.enabled && c.video) {
            let Some(cid) = c.compound() else {
                continue;
            };
            let Some(k) = p.played(cid) else {
                continue;
            };
            let rates = crate::conform::Rates::new(k.sheet().fps, fps);
            let cut = crate::nesting::stretches(c, TrackKind::Audio);
            let parts: Vec<Timed<&Clip>> = match cut.is_empty() {
                true => vec![c],
                false => cut.iter().map(Timed::view).collect(),
            };
            let mut inner = Vec::new();
            if is_nested(p, cid)
                && let Some(tl) = p.whole_timeline(cid)
                && let Some(sub) = tl.subtitles.iter().find(|s| s.shown)
            {
                for q in &sub.cues {
                    inner.push(baked_cue(p, q, &sub.style));
                }
            }
            let mut inner_tracks = k.contents().tracks.clone();
            inner_tracks.retain(|n| crate::nesting::plays_track(k, &c, n));
            collect_subtitles(p, &inner_tracks, k.sheet().fps, depth - 1, &mut inner);
            for mut q in inner {
                if let Some(r) = rates {
                    crate::conform::cue(&mut q, r);
                }
                for &part in &parts {
                    if let Some(mapped) = map_cue(&q, part) {
                        out.push(mapped);
                    }
                }
            }
        }
    }
}

pub fn nested_subtitles(p: &Project, sheet_id: &SheetId) -> Vec<Cue> {
    let mut nested = Vec::new();
    collect_subtitles(
        p,
        p.tracks(sheet_id),
        p.fps(),
        crate::nesting::NESTED,
        &mut nested,
    );
    nested.sort_by_key(|c| (c.start, c.end()));
    nested
}

pub fn merge_subtitles(
    p: &Project,
    style: &SubtitleStyle,
    host: &[Cue],
    nested: Vec<Cue>,
) -> (SubtitleStyle, Vec<Cue>) {
    if nested.is_empty() {
        let mut cues = host.to_vec();
        for c in &mut cues {
            c.color = p.speakers.color_of(c);
        }
        return (style.clone(), cues);
    }
    let mut cues: Vec<Cue> = host.iter().map(|c| baked_cue(p, c, style)).collect();
    cues.extend(nested);
    cues.sort_by_key(|c| (c.start, c.end()));
    (SubtitleStyle::default(), cues)
}

pub fn shown_subtitles_in(
    p: &Project,
    tracks: &Tracks,
    subtitles: &[SubtitleTrack],
    fps: Rational,
) -> Option<(SubtitleStyle, Vec<Cue>)> {
    let host = subtitles.iter().find(|t| t.shown);
    let mut nested = Vec::new();
    collect_subtitles(p, tracks, fps, crate::nesting::NESTED, &mut nested);
    nested.sort_by_key(|c| (c.start, c.end()));
    match (host, nested.is_empty()) {
        (None, true) => None,
        (None, false) => Some((SubtitleStyle::default(), nested)),
        (Some(t), _) => Some(merge_subtitles(p, &t.style, &t.cues, nested)),
    }
}

pub fn shown_subtitles(p: &Project, sheet_id: &SheetId) -> Option<(SubtitleStyle, Vec<Cue>)> {
    shown_subtitles_in(p, p.tracks(sheet_id), p.subtitles(sheet_id), p.fps())
}
