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

pub fn implied(p: &Project, media: &Media, source: &Marks) -> Option<Implied> {
    let t = &p.marks;
    if t.audio.is_some() || source.audio.is_some() {
        return None;
    }
    match (source.mark_in, source.mark_out, t.mark_in, t.mark_out) {
        (Some(a), Some(b), Some(i), None) => {
            Some(Implied::TimelineOut(i + length(p, media, (a, b))))
        }
        (Some(a), Some(b), None, Some(o)) => {
            let i = o - length(p, media, (a, b));
            (i >= 0).then_some(Implied::TimelineIn(i))
        }
        (Some(a), None, Some(i), Some(o)) => {
            Some(Implied::SourceOut(source_out(p, media, a, o - i)))
        }
        (None, Some(b), Some(i), Some(o)) => Some(Implied::SourceIn(source_in(p, media, b, o - i))),
        _ => None,
    }
}

pub fn retimed(p: &Project, media: &Media, source: &Marks, dragged: Implied) -> Option<Implied> {
    let t = &p.marks;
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
