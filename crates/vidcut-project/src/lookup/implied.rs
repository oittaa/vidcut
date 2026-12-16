use crate::model::SheetId;
use crate::model::{Marks, Media, Project};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Implied {
    TimelineIn(i64),
    TimelineOut(i64),
    SourceIn(i64),
    SourceOut(i64),
}

impl Implied {
    pub fn frame(self) -> i64 {
        match self {
            Self::TimelineIn(f) | Self::TimelineOut(f) | Self::SourceIn(f) | Self::SourceOut(f) => {
                f
            }
        }
    }

    pub fn is_in(self) -> bool {
        matches!(self, Self::TimelineIn(_) | Self::SourceIn(_))
    }

    pub fn on_timeline(self) -> bool {
        matches!(self, Self::TimelineIn(_) | Self::TimelineOut(_))
    }

    pub fn at(self, frame: i64) -> Self {
        match self {
            Self::TimelineIn(_) => Self::TimelineIn(frame),
            Self::TimelineOut(_) => Self::TimelineOut(frame),
            Self::SourceIn(_) => Self::SourceIn(frame),
            Self::SourceOut(_) => Self::SourceOut(frame),
        }
    }
}

fn span(p: &Project, media: &Media, (a, b): (i64, i64)) -> (i64, i64) {
    let ((x, y), _) = p.on_timeline(media, (a, b));
    (x, y.min(p.media_limit(media)))
}

fn length(p: &Project, media: &Media, range: (i64, i64)) -> i64 {
    let (x, y) = span(p, media, range);
    (y - x).max(0)
}

fn source_out(p: &Project, media: &Media, from: i64, len: i64) -> i64 {
    let (x, y) = span(p, media, (from, p.clip_frames(media)));
    p.clip_span(media, (x, (x + len).min(y))).1
}

fn source_in(p: &Project, media: &Media, to: i64, len: i64) -> i64 {
    let (x, y) = span(p, media, (0, to));
    p.clip_span(media, ((y - len).max(x), y)).0
}

fn spanned(p: &Project, media: &Media, m: &Marks) -> Marks {
    let len = p.clip_frames(media);
    let (v, a) = (m.video(), m.audio());
    let first = |x: Option<i64>| x.unwrap_or(0);
    let last = |x: Option<i64>| x.unwrap_or(len);
    Marks {
        mark_in: (v.mark_in.or(a.mark_in)).map(|_| first(v.mark_in).min(first(a.mark_in))),
        mark_out: (v.mark_out.or(a.mark_out)).map(|_| last(v.mark_out).max(last(a.mark_out))),
        audio: None,
    }
}

fn located(
    p: &Project,
    sheet_id: &SheetId,
    media: &Media,
    source: &Marks,
) -> Option<(Implied, bool)> {
    let t = p.marks(sheet_id);
    if t.audio.is_some() {
        return None;
    }
    let source = &spanned(p, media, source);
    match (source.mark_in, source.mark_out, t.mark_in, t.mark_out) {
        (Some(a), Some(b), Some(i), None) => {
            Some((Implied::TimelineOut(i + length(p, media, (a, b))), true))
        }
        (Some(a), Some(b), None, Some(o)) => {
            let i = o - length(p, media, (a, b));
            Some((Implied::TimelineIn(i.max(0)), i >= 0))
        }
        (Some(a), None, Some(i), Some(o)) => {
            let (x, y) = span(p, media, (a, p.clip_frames(media)));
            let out = source_out(p, media, a, o - i);
            Some((Implied::SourceOut(out), x + o - i <= y))
        }
        (None, Some(b), Some(i), Some(o)) => {
            let (x, y) = span(p, media, (0, b));
            let shown = y - (o - i) >= x;
            Some((Implied::SourceIn(source_in(p, media, b, o - i)), shown))
        }
        _ => None,
    }
}

pub fn implied(p: &Project, sheet_id: &SheetId, media: &Media, source: &Marks) -> Option<Implied> {
    located(p, sheet_id, media, source)
        .filter(|&(_, shown)| shown)
        .map(|(i, _)| i)
}

pub fn reached(p: &Project, sheet_id: &SheetId, media: &Media, source: &Marks) -> Option<Implied> {
    let last = p.clip_frames(media) - 1;
    located(p, sheet_id, media, source).map(|(i, _)| match i {
        Implied::SourceOut(f) => Implied::SourceOut(f.min(last)),
        i => i,
    })
}

pub fn retimed(
    p: &Project,
    sheet_id: &SheetId,
    media: &Media,
    source: &Marks,
    dragged: Implied,
) -> Option<Implied> {
    if source.audio.is_some() && dragged.on_timeline() {
        return None;
    }
    let source = &spanned(p, media, source);
    let t = p.marks(sheet_id);
    match dragged {
        Implied::TimelineOut(f) => {
            let len = (f - t.mark_in?).max(1);
            Some(Implied::SourceOut(source_out(
                p,
                media,
                source.mark_in?,
                len,
            )))
        }
        Implied::TimelineIn(f) => {
            let len = (t.mark_out? - f).max(1);
            Some(Implied::SourceIn(source_in(
                p,
                media,
                source.mark_out?,
                len,
            )))
        }
        Implied::SourceOut(f) => {
            let a = source.mark_in?;
            let len = length(p, media, (a, f.max(a + 1)));
            Some(Implied::TimelineOut(t.mark_in? + len.max(1)))
        }
        Implied::SourceIn(f) => {
            let b = source.mark_out?;
            let len = length(p, media, (f.min(b - 1).max(0), b));
            Some(Implied::TimelineIn((t.mark_out? - len.max(1)).max(0)))
        }
    }
}
