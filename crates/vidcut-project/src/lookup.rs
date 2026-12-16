pub mod automation;
pub mod beside;
pub mod buses;
pub mod clip_filter;
pub mod clip_markers;
pub mod color_groups;
pub mod compound;
pub mod filmstrip;
pub mod gallery;
pub mod grade;
pub mod grade_masks;
pub mod grade_mattes;
pub mod grade_versions;
pub mod group_versions;
pub mod implied;
pub mod index;
pub mod input_sizing;
pub mod inserts;
pub mod keyframes;
pub mod linked;
pub mod motion;
pub mod multicam;
pub mod nested;
pub mod normalize;
pub mod parts;
pub mod picture;
pub mod recording;
pub mod render;
pub mod speed;
pub mod subtitles;
pub mod takes;
pub mod timelines;
pub mod titles;
pub mod tracks;
pub mod transition;

use crate::error::{Error, Result};
use crate::model::SheetId;
use crate::model::{
    Clip, ClipId, Edge, MAIN, Media, MediaId, MediaUpscaler, Project, Sharpness, Timed, TrackClip,
    TrackKind, TrackView, Tracks, Upscaler,
};

pub fn main_index(p: &Project, sheet_id: &SheetId) -> usize {
    p.track_index(sheet_id, MAIN).expect("every project has V1")
}

pub fn unlocked(p: &Project, sheet_id: &SheetId, ti: usize) -> Result<()> {
    if p.tracks(sheet_id).at(ti).locked {
        return Err(Error::invalid(format!(
            "track {} is locked",
            p.tracks(sheet_id).at(ti).place()
        )));
    }
    Ok(())
}

pub fn locate(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<(usize, usize)> {
    let (ti, ci) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    unlocked(p, sheet_id, ti)?;
    Ok((ti, ci))
}

pub const VIDEO_TRACKS: u32 = 99;

pub const AUDIO_TRACKS: u32 = 999;

pub fn nearest_edit(p: &Project, sheet_id: &SheetId, playhead: i64) -> i64 {
    let main = p.track(sheet_id, MAIN);
    let end = main.and_then(|t| t.clips.last()).map_or(0, |c| c.end());
    let points = main.map_or(vec![0], |t| t.edits_beside(playhead));
    points
        .into_iter()
        .min_by_key(|&e| ((e - playhead).abs(), e == end, std::cmp::Reverse(e)))
        .unwrap_or(0)
}

pub fn edit_has_handles(p: &Project, sheet_id: &SheetId, e: i64) -> bool {
    let Some(t) = p.track(sheet_id, MAIN) else {
        return true;
    };
    let stuck = |c: Option<Timed<&Clip>>, tail| {
        c.filter(|c| !c.is_generator())
            .and_then(|c| Some(p.clip_room(&c, tail, p.fps())? == 0))
            .unwrap_or(false)
    };
    !stuck(t.clips.ending(e), true) && !stuck(t.clips.starting(e), false)
}

pub fn first_start(p: &Project, sheet_id: &SheetId, ids: &[ClipId], alone: bool) -> i64 {
    let gone = match alone {
        true => ids.to_vec(),
        false => linked::with_ties(p, sheet_id, ids),
    };
    gone.iter()
        .filter_map(|&id| p.find_clip(sheet_id, id))
        .map(|(ti, ci)| p.tracks(sheet_id).at(ti).clips.at(ci).start)
        .min()
        .unwrap_or(0)
}

pub type ClipSpans = (ClipId, Vec<(i64, i64)>);

pub fn merged(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub fn gap_at(t: TrackView<'_>, f: i64) -> Option<(i64, i64)> {
    let beside = t.rows().map(|row| {
        let next = row.partition_point(|c| c.start <= f);
        let prev = next.checked_sub(1).map_or(0, |i| row.at(i).end());
        (prev, row.get(next).map(|c| c.start))
    });
    let (prev, next): (Vec<i64>, Vec<Option<i64>>) = beside.unzip();
    let prev = prev.into_iter().max().unwrap_or(0);
    (prev <= f.max(0)).then_some((prev, next.into_iter().flatten().min()?))
}

pub fn gaps_on(p: &Project, sheet_id: &SheetId, auto_select: bool) -> Vec<(i64, i64)> {
    let filled = merged(
        p.tracks(sheet_id)
            .iter()
            .filter(|t| !auto_select || t.auto_select)
            .flat_map(TrackView::every_clip)
            .map(|c| (c.start, c.end()))
            .collect(),
    );
    let mut gaps = Vec::new();
    if let Some(&(first, _)) = filled.first()
        && first > 0
    {
        gaps.push((0, first));
    }
    gaps.extend(filled.windows(2).map(|w| (w[0].1, w[1].0)));
    gaps
}

pub fn mark_clip_span_on(tracks: &Tracks, at: i64, auto_select: bool) -> Option<(i64, i64)> {
    let mut tracks: Vec<TrackView<'_>> = tracks
        .iter()
        .filter(|t| !auto_select || t.auto_select)
        .collect();
    tracks.sort_by_key(|t| match t.kind {
        TrackKind::Video => (0, t.number()),
        _ => (1, t.number()),
    });
    tracks
        .iter()
        .find_map(|t| t.top_at(at).map(|c| (c.start, c.end())))
        .or_else(|| tracks.iter().find_map(|t| gap_at(*t, at)))
}

pub fn mark_clip_span(
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    auto_select: bool,
) -> Option<(i64, i64)> {
    mark_clip_span_on(p.tracks(sheet_id), at, auto_select)
}

pub fn least_move(
    p: &Project,
    sheet_id: &SheetId,
    parts: &linked::Parts,
    stays: bool,
    gap: bool,
) -> i64 {
    let main = p.tracks(sheet_id).at(main_index(p, sheet_id));
    let on_main = |&id: &ClipId| main.index_of(id).is_some();
    let along = stays && !gap && parts.leads.iter().any(on_main);
    let goes = |lead: &ClipId| !along || on_main(lead);
    let leads = parts.leads.iter().filter(|lead| goes(lead));
    let rest = parts.rest.iter().filter(|(_, lead)| goes(lead));
    let moved: Vec<ClipId> = leads.chain(rest.map(|(id, _)| id)).copied().collect();
    -first_start(p, sheet_id, &moved, true)
}

pub fn move_room(p: &Project, sheet_id: &SheetId, ids: &[ClipId], stays: bool, gap: bool) -> i64 {
    let mut parts = linked::parts(p, sheet_id, ids);
    let free = |id: ClipId| {
        (p.find_clip(sheet_id, id)).is_some_and(|(ti, _)| !p.tracks(sheet_id).at(ti).locked)
    };
    parts.rest.retain(|&(id, _)| free(id));
    least_move(p, sheet_id, &parts, stays, gap)
}

pub fn check_source(p: &Project, c: &Clip) -> Result<()> {
    let heard = c.heard();
    let c: &Clip = &heard;
    if c.duration < 1 {
        return Err(Error::invalid(format!(
            "{} would be shorter than one frame",
            c.id
        )));
    }
    if c.is_generator() {
        return Ok(());
    }
    if let Some(cid) = c.compound() {
        let k = p
            .played(cid)
            .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
        let frames = k.frames(p);
        let play = crate::pace::ClipPlay::of(p, c);
        if !play.fits_source(c.duration, frames as f64) {
            let (lo, hi) = play.shown_range(c.duration, None);
            return Err(Error::invalid(format!(
                "{} would need frames {lo}..{hi} of its compound, which has 0..{frames}",
                c.id
            )));
        }
        return Ok(());
    }
    let m = media_of(p, c.media())?;
    let fps = p.fps();
    if m.is_still() {
        let (lo, hi) = c.shown();
        let limit = p.media_limit(m);
        if hi - lo > limit {
            return Err(Error::invalid(format!(
                "{} would show {} frames of {}, but a still lasts at most {limit}",
                c.id,
                hi - lo,
                m.id
            )));
        }
        return Ok(());
    }
    let (_, limit) = p.media_limit_at(m, fps);
    let have_end = limit.ceil() as i64;
    let play = crate::pace::ClipPlay::of(p, c);
    if !play.fits_source(c.duration, limit) {
        let (lo, hi) = play.shown_range(c.duration, None);
        return Err(Error::invalid(format!(
            "{} would need source frames {lo}..{hi}, but {} has 0..{have_end}",
            c.id, m.id
        )));
    }
    if c.audio.is_some() {
        let audio_play = crate::pace::ClipPlay::heard_of(p, c);
        if !audio_play.fits_source(c.duration, limit) {
            let (s, e) = audio_play.shown_range(c.duration, None);
            return Err(Error::invalid(format!(
                "{}'s audio would need source frames {s}..{e}, but {} has 0..{have_end}",
                c.id, m.id
            )));
        }
    }
    Ok(())
}

pub fn check_pasted(p: &Project, c: &Clip) -> Result<()> {
    let heard = c.heard();
    let c: &Clip = &heard;
    if c.duration < 1 {
        return Err(Error::invalid(format!(
            "{} would be shorter than one frame",
            c.id
        )));
    }
    if c.is_generator() {
        return Ok(());
    }
    if let Some(cid) = c.compound() {
        let k = p
            .played(cid)
            .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
        let frames = k.frames(p);
        if frames <= 0 {
            return Err(Error::invalid(format!("{} has no frames", k.name())));
        }
        let play = crate::pace::ClipPlay::of(p, c);
        if !play.fits_clamped(c.duration, frames as f64, p.fps()) {
            let (lo, hi) = play.shown_range(c.duration, None);
            return Err(Error::invalid(format!(
                "{} would need frames {lo}..{hi} of its compound, which has 0..{frames}",
                c.id
            )));
        }
        return Ok(());
    }
    let m = media_of(p, c.media())?;
    if m.is_still() {
        let (lo, hi) = c.shown();
        let limit = p.media_limit(m);
        if hi - lo > limit {
            return Err(Error::invalid(format!(
                "{} would show {} frames of {}, but a still lasts at most {limit}",
                c.id,
                hi - lo,
                m.id
            )));
        }
        return Ok(());
    }
    let fps = p.fps();
    let (_, limit) = p.media_limit_at(m, fps);
    if limit <= crate::pace::TIME_EPS {
        return Err(Error::invalid(format!("{} has no frames", m.id)));
    }
    let have_end = limit.ceil() as i64;
    let play = crate::pace::ClipPlay::of(p, c);
    if !play.fits_clamped(c.duration, limit, fps) {
        let (lo, hi) = play.shown_range(c.duration, None);
        return Err(Error::invalid(format!(
            "{} would need source frames {lo}..{hi}, but {} has 0..{have_end}",
            c.id, m.id
        )));
    }
    if c.audio.is_some() {
        let audio_play = crate::pace::ClipPlay::heard_of(p, c);
        if !audio_play.fits_clamped(c.duration, limit, fps) {
            let (s, e) = audio_play.shown_range(c.duration, None);
            return Err(Error::invalid(format!(
                "{}'s audio would need source frames {s}..{e}, but {} has 0..{have_end}",
                c.id, m.id
            )));
        }
    }
    Ok(())
}

fn exact_span(play: &crate::pace::ClipPlay, dur: i64) -> (f64, f64) {
    if play.pace.map.len() == 1 {
        let a = play.exact_media_pos(0.0);
        let b = play.exact_media_pos(dur as f64);
        return (a.min(b), a.max(b));
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..=dur {
        let x = play.exact_media_pos(k as f64);
        lo = lo.min(x);
        hi = hi.max(x);
    }
    (lo, hi)
}

pub fn check_trimmed(p: &Project, old: &Clip, new: &Clip) -> Result<()> {
    let old_h = old.heard();
    let new_h = new.heard();
    let (old, new): (&Clip, &Clip) = (&old_h, &new_h);
    let Err(err) = check_source(p, new) else {
        return Ok(());
    };
    if new.duration < 1
        || old.source != new.source
        || p.clip_media(new).is_some_and(Media::is_still)
    {
        return Err(err);
    }
    let fps = p.fps();
    let Some((_, limit)) = p.source_limit_at(new, fps) else {
        return Err(err);
    };
    let eps = crate::pace::TIME_EPS;
    let within_old = |old_play: &crate::pace::ClipPlay, new_play: &crate::pace::ClipPlay| {
        let (old_lo, old_hi) = exact_span(old_play, old.duration);
        let edge_ok = |k: i64| {
            if new_play.frame_overlaps(k, limit) {
                return true;
            }
            let x = new_play.exact_media_pos(k as f64);
            let y = new_play.exact_media_pos((k + 1) as f64);
            x.min(y) >= old_lo - eps && x.max(y) <= old_hi + eps
        };
        if new_play.pace.map.len() == 1 {
            edge_ok(0) && edge_ok(new.duration - 1)
        } else {
            (0..new.duration).all(edge_ok)
        }
    };
    let video_ok = within_old(&p.clip_play_at(old, fps), &p.clip_play_at(new, fps));
    let audio_ok = new.audio.is_none()
        || within_old(
            &crate::pace::ClipPlay::heard_of(p, old),
            &crate::pace::ClipPlay::heard_of(p, new),
        );
    if video_ok && audio_ok {
        return Ok(());
    }
    Err(err)
}

pub fn edit_pair(t: TrackView<'_>, ci: usize, edge: Edge) -> Option<(usize, usize)> {
    let (a, b) = match edge {
        Edge::Tail => (ci, ci + 1),
        Edge::Head => (ci.wrapping_sub(1), ci),
    };
    (a < t.clips.len() && b < t.clips.len() && t.clips.at(a).end() == t.clips.at(b).start)
        .then_some((a, b))
}

pub struct AudioEdit {
    pub ti: usize,
    pub out: Option<usize>,
    pub inc: Option<usize>,
    pub least: i64,
    pub most: i64,
}

pub fn sound_clips(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<Vec<ClipId>> {
    let (ti, _) = locate(p, sheet_id, id)?;
    if p.tracks(sheet_id).at(ti).kind == TrackKind::Audio {
        return Ok(vec![id]);
    }
    let on_audio = |&x: &ClipId| {
        p.find_clip(sheet_id, x)
            .is_some_and(|(t, _)| p.tracks(sheet_id).at(t).kind == TrackKind::Audio)
    };
    let sounds: Vec<ClipId> = p.tied(sheet_id, id).into_iter().filter(on_audio).collect();
    if sounds.is_empty() {
        return Err(Error::invalid("no clip at this edit has sound"));
    }
    Ok(sounds)
}

pub fn audio_edit(p: &Project, sheet_id: &SheetId, id: ClipId, edge: Edge) -> Result<AudioEdit> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let t = &p.tracks(sheet_id).at(ti);
    let (out, inc) = match (edit_pair(*t, ci, edge), edge) {
        (Some((a, b)), _) => (Some(a), Some(b)),
        (None, Edge::Tail) => (Some(ci), None),
        (None, Edge::Head) => (None, Some(ci)),
    };
    let c = |i: usize| t.clips.at(i);
    let (least, most) = match (out, inc) {
        (Some(a), Some(b)) => (1 - c(a).duration, c(b).duration - 1),
        (Some(i), _) => (
            1 - c(i).duration,
            t.clips
                .get(i + 1)
                .map_or(i64::MAX, |n| n.start - c(i).end()),
        ),
        (_, Some(i)) => (
            i.checked_sub(1).map_or(0, |k| t.clips.at(k).end()) - c(i).start,
            c(i).duration - 1,
        ),
        (None, None) => (0, 0),
    };
    Ok(AudioEdit {
        ti,
        out,
        inc,
        least: least.min(0),
        most: most.max(0),
    })
}

pub fn audio_moved(
    p: &Project,
    sheet_id: &SheetId,
    e: &AudioEdit,
    by: i64,
) -> Result<Vec<(usize, Timed)>> {
    let mut moved = Vec::new();
    for (i, tail) in [(e.out, true), (e.inc, false)] {
        let Some(i) = i else {
            continue;
        };
        let mut c = p.tracks(sheet_id).at(e.ti).clips.at(i).cloned();
        let was = c.clone();
        if tail {
            c.duration += by;
        } else {
            c.move_head(by);
        }
        check_trimmed(p, &was, &c)?;
        moved.push((i, c));
    }
    Ok(moved)
}

pub fn furthest(from: i64, dir: i64, fits: impl Fn(i64) -> bool) -> i64 {
    let (mut ok, mut step) = (from, 1i64);
    while step < 1 << 40 && fits(from + dir * step) {
        ok = from + dir * step;
        step *= 2;
    }
    let mut bad = from + dir * step;
    while (bad - ok).abs() > 1 {
        let mid = ok + (bad - ok) / 2;
        if fits(mid) {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    ok
}

pub fn audio_roll_room(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
) -> Result<(i64, i64)> {
    let (mut least, mut most) = (i64::MIN, i64::MAX);
    for s in sound_clips(p, sheet_id, id)? {
        let e = audio_edit(p, sheet_id, s, edge)?;
        let fits =
            |by: i64| (e.least..=e.most).contains(&by) && audio_moved(p, sheet_id, &e, by).is_ok();
        least = least.max(furthest(0, -1, fits));
        most = most.min(furthest(0, 1, fits));
    }
    Ok((least, most))
}

pub const ISOLATION: std::ops::RangeInclusive<f64> = 0.0..=100.0;

pub fn isolation_runs(on: Option<bool>, amount: Option<f64>) -> bool {
    match (on, amount) {
        (Some(false), _) | (None, None) => false,
        (_, Some(a)) => a > 0.0,
        (Some(true), None) => true,
    }
}

pub const CLIP_COLORS: &[(&str, [u8; 3])] = &[
    ("orange", [235, 110, 30]),
    ("apricot", [250, 165, 60]),
    ("yellow", [225, 190, 40]),
    ("lime", [160, 200, 30]),
    ("olive", [100, 150, 40]),
    ("green", [70, 145, 100]),
    ("teal", [0, 150, 150]),
    ("navy", [25, 75, 130]),
    ("blue", [70, 115, 225]),
    ("purple", [150, 110, 220]),
    ("violet", [205, 90, 145]),
    ("pink", [235, 140, 180]),
    ("tan", [185, 175, 150]),
    ("beige", [200, 160, 120]),
    ("brown", [150, 100, 20]),
    ("chocolate", [130, 85, 60]),
];

pub fn track_colors() -> &'static [(&'static str, [u8; 3])] {
    &CLIP_COLORS[..14]
}

pub fn track_color(t: TrackView<'_>) -> &str {
    t.head.color.as_deref().unwrap_or(usual_track_color(t.kind))
}

pub fn usual_track_color(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "blue",
        TrackKind::Audio => "green",
    }
}

const USUAL_BUS_COLOR: &str = "orange";

pub fn bus_color(b: &crate::model::Bus) -> &str {
    b.color.as_deref().unwrap_or(USUAL_BUS_COLOR)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpscaleSet {
    pub on: Option<bool>,
    pub sharpness: Option<Sharpness>,
    pub upscaler: Option<MediaUpscaler>,
}

impl UpscaleSet {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn media_of(p: &Project, id: Option<MediaId>) -> Result<&Media> {
    id.and_then(|id| p.media(id)).ok_or_else(|| {
        let id = id.map(|id| id.to_string()).unwrap_or_default();
        Error::not_found(format!("no media {id}"))
    })
}

pub fn pooled_of(p: &Project, id: Option<MediaId>) -> Result<&Media> {
    id.and_then(|id| p.pooled(id)).ok_or_else(|| {
        let id = id.map(|id| id.to_string()).unwrap_or_default();
        Error::not_found(format!("no media {id}"))
    })
}

pub fn ai_upscalers(p: &Project, ids: &[MediaId], set: &UpscaleSet) -> Vec<Upscaler> {
    let mut out = Vec::new();
    for m in ids.iter().filter_map(|&id| p.media(id)) {
        let mut s = m.upscale;
        s.on = set.on.unwrap_or(s.on);
        s.upscaler = set.upscaler.unwrap_or(s.upscaler);
        let s = crate::model::upscale_of(s, &p.settings);
        if s.ai() && !out.contains(&s.upscaler) {
            out.push(s.upscaler);
        }
    }
    out
}

pub const MARKER_COLORS: &[&str] = &[
    "blue", "cyan", "green", "yellow", "red", "pink", "purple", "fuchsia", "rose", "lavender",
    "sky", "mint", "lemon", "sand", "cocoa", "cream",
];

pub fn clean_keywords(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        for part in item.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

pub fn copy_clips(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Result<Vec<TrackClip>> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to copy"));
    }
    let mut clips = linked::with_ties(p, sheet_id, ids)
        .into_iter()
        .map(|id| {
            p.find_clip(sheet_id, id)
                .map(|(ti, ci)| TrackClip {
                    track: p.tracks(sheet_id).at(ti).place(),
                    clip: p.tracks(sheet_id).at(ti).clips.at(ci).cloned(),
                    automation: automation::of_clip(
                        p.tracks(sheet_id).at(ti),
                        p.tracks(sheet_id).at(ti).clips.at(ci),
                    ),
                })
                .ok_or_else(|| Error::not_found(format!("no clip {id}")))
        })
        .collect::<Result<Vec<_>>>()?;
    clips.sort_by_key(|c| c.clip.start);
    clips.dedup_by(|a, b| a.clip.id == b.clip.id);
    Ok(clips)
}
