use vidcut_base::error::{Error, Result};
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;
use vidcut_project::model::TrackView;
use vidcut_project::model::Tracks;
use vidcut_project::model::{
    Clip, ClipId, Marks, Media, Played, Project, Timed, TimelineId, TrackKind,
};
use vidcut_project::pace::ClipPlay;
use vidcut_project::time::Rational;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Opens {
    Media(MediaId),
    Compound(TimelineId),
    Timeline(TimelineId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub opens: Opens,
    pub frame: i64,
    pub marks: Marks,
}

fn matchable(p: &Project, c: &Clip) -> bool {
    match c.compound() {
        Some(_) => p.clip_played(c).is_some(),
        None => !c.is_generator() && p.clip_media(c).is_some(),
    }
}

fn ordered<'a>(tracks: impl IntoIterator<Item = TrackView<'a>>) -> Vec<TrackView<'a>> {
    let mut out: Vec<TrackView<'_>> = tracks.into_iter().collect();
    out.sort_by_key(|t| match t.kind {
        TrackKind::Video => (0, usize::MAX - t.number()),
        _ => (1, t.number()),
    });
    out
}

fn ranked<'a>(tracks: impl IntoIterator<Item = TrackView<'a>>) -> Vec<TrackView<'a>> {
    ordered(tracks.into_iter().filter(|t| t.auto_select))
}

fn under<'a>(
    p: &Project,
    tracks: Vec<TrackView<'a>>,
    at: i64,
    take: impl Fn(&Clip) -> bool,
) -> Option<Timed<&'a Clip>> {
    tracks
        .into_iter()
        .find_map(|t| (t.clips.under(at)).filter(|c| matchable(p, c) && take(c)))
}

fn pick<'a>(
    p: &Project,
    tracks: impl IntoIterator<Item = TrackView<'a>>,
    at: i64,
) -> Option<Timed<&'a Clip>> {
    under(p, ranked(tracks), at, |_| true)
}

pub fn target(
    p: &Project,
    sheet_id: &SheetId,
    selected: impl Fn(ClipId) -> bool,
    at: i64,
) -> Option<ClipId> {
    under(p, ordered(p.tracks(sheet_id)), at, |c| selected(c.id))
        .or_else(|| pick(p, p.tracks(sheet_id), at))
        .map(|c| c.id)
}

fn file_source(p: &Project, c: Timed<&Clip>, m: &Media, fps: Rational, at: i64) -> Source {
    let h = c.heard();
    let end = p.clip_frames(m).max(1);
    let per = if m.is_still() {
        Rational::ONE
    } else {
        m.rate(p.settings.fps).over(fps)
    };
    let play = ClipPlay::new(h.source_in, h.phase, h.pace(), per);
    let (lo, hi) = play.shown_range(h.duration, (!m.is_still()).then_some(end));
    let mark_in = lo.clamp(0, end - 1);
    let mark_out = hi.clamp(mark_in + 1, end);
    Source {
        opens: Opens::Media(m.id),
        frame: match m.is_still() {
            true => play.raw_media_frame(at - h.start),
            false => play.media_frame(at - h.start, end),
        },
        marks: Marks {
            mark_in: Some(mark_in),
            mark_out: Some(mark_out),
            audio: None,
        },
    }
}

fn compound_source(p: &Project, c: Timed<&Clip>, k: Played<'_>, at: i64) -> Source {
    let end = k.frames(p).max(1);
    let h = c.heard();
    let play = ClipPlay::new(h.source_in, h.phase, h.pace(), k.sheet().fps.over(p.fps()));
    let (lo, hi) = play.shown_range(c.duration, Some(end));
    let mark_in = lo.clamp(0, end - 1);
    let mark_out = hi.clamp(mark_in + 1, end);
    let opens = match vidcut_project::nesting::is_nested(p, k.id()) {
        true => Opens::Timeline(k.id()),
        false => Opens::Compound(k.id()),
    };
    Source {
        opens,
        frame: play.media_frame(at - c.start, end),
        marks: Marks {
            mark_in: Some(mark_in),
            mark_out: Some(mark_out),
            audio: None,
        },
    }
}

fn source_in(p: &Project, c: Timed<&Clip>, fps: Rational, at: i64, depth: usize) -> Result<Source> {
    let Some(k) = p.clip_played(&c) else {
        let m = (p.clip_media(&c))
            .filter(|_| !c.is_generator())
            .ok_or_else(|| Error::invalid(format!("{} plays no file", c.id)))?;
        return Ok(file_source(p, c, m, fps, at));
    };
    if depth > p.compounds.len() + p.timelines.len() {
        return Err(Error::invalid(format!("{} plays no file", c.id)));
    }
    let h = c.heard();
    let play = ClipPlay::new(h.source_in, h.phase, h.pace(), k.sheet().fps.over(fps));
    let inner = play.media_frame(at - c.start, k.frames(p).max(1));
    let tracks =
        (k.contents().tracks.iter()).filter(|t| vidcut_project::nesting::plays_track(k, &c, *t));
    let under = pick(p, tracks, inner)
        .ok_or_else(|| Error::not_found(format!("{} has no clip at that frame", k.name())))?;
    source_in(p, under, k.sheet().fps, inner, depth + 1)
}

pub fn source_of(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    at: i64,
    inner: bool,
) -> Result<Source> {
    let c = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let pooled = (p.clip_played(&c)).filter(|k| {
        !inner
            && (p.pooled_compound(k.id()).is_some()
                || vidcut_project::nesting::is_nested(p, k.id()))
    });
    match pooled {
        Some(k) => Ok(compound_source(p, c, k, at)),
        None => source_in(p, c, p.fps(), at, 0),
    }
}

pub fn inside<'a>(p: &Project, k: impl Into<Played<'a>>, at: i64) -> Result<Source> {
    let k = k.into();
    let under = pick(p, k.contents().tracks, at)
        .ok_or_else(|| Error::not_found(format!("{} has no clip at that frame", k.name())))?;
    source_in(p, under, k.sheet().fps, at, 0)
}

fn first_at(c: Timed<&Clip>, per_frame: Rational, end: Option<i64>, target: i64) -> Option<i64> {
    let h = c.heard();
    let play = ClipPlay::new(h.source_in, h.phase, h.pace(), per_frame);
    (h.start..h.end()).find(|&t| {
        let f = match end {
            Some(n) => play.media_frame(t - h.start, n),
            None => play.raw_media_frame(t - h.start),
        };
        f == target
    })
}

fn showing(p: &Project, tracks: &Tracks, fps: Rational, s: &Source) -> Vec<i64> {
    let media = match s.opens {
        Opens::Media(id) => id,
        Opens::Compound(cid) | Opens::Timeline(cid) => {
            let Some(k) = p.played(cid) else {
                return Vec::new();
            };
            let per = k.sheet().fps.over(fps);
            let end = k.frames(p).max(1);
            return (ranked(tracks).into_iter())
                .flat_map(TrackView::every_clip)
                .filter(|c| c.compound() == Some(cid))
                .filter_map(|c| first_at(c, per, Some(end), s.frame))
                .collect();
        }
    };
    let Some(m) = p.media(media) else {
        return Vec::new();
    };
    let per = if m.is_still() {
        Rational::ONE
    } else {
        m.rate(p.settings.fps).over(fps)
    };
    let end = (!m.is_still()).then(|| p.clip_frames(m).max(1));
    (ranked(tracks).into_iter())
        .flat_map(TrackView::every_clip)
        .filter(|c| c.media() == Some(m.id) && c.compound().is_none() && !c.is_generator())
        .filter_map(|c| first_at(c, per, end, s.frame))
        .collect()
}

fn next(frames: Vec<i64>, after: i64) -> Option<i64> {
    let later = frames.iter().copied().filter(|&t| t > after).min();
    later.or_else(|| frames.into_iter().min())
}

pub fn in_compound<'a>(p: &Project, k: impl Into<Played<'a>>, s: &Source) -> Option<i64> {
    let k = k.into();
    showing(p, k.contents().tracks, k.sheet().fps, s)
        .into_iter()
        .min()
}

pub fn on_timeline(p: &Project, sheet_id: &SheetId, s: &Source, after: i64) -> Option<i64> {
    next(showing(p, p.tracks(sheet_id), p.fps(), s), after)
}

pub fn compound_on_timeline<'a>(
    p: &Project,
    sheet_id: &SheetId,
    k: impl Into<Played<'a>>,
    at: i64,
    after: i64,
) -> Result<i64> {
    let k = k.into();
    let per = k.sheet().fps.over(p.fps());
    let end = k.frames(p).max(1);
    let nested: Vec<i64> = (ranked(p.tracks(sheet_id)).into_iter())
        .flat_map(TrackView::every_clip)
        .filter(|c| c.compound() == Some(k.id()))
        .filter_map(|c| first_at(c, per, Some(end), at))
        .collect();
    if let Some(t) = next(nested, after) {
        return Ok(t);
    }
    let s = inside(p, k, at)?;
    on_timeline(p, sheet_id, &s, after).ok_or_else(unmatched)
}

pub fn unmatched() -> Error {
    Error::not_found("no clip in the timeline shows this frame")
}
