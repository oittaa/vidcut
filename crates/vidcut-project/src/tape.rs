use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{GroupClip, MediaId, Project};
use crate::time::Rational;
use vidcut_base::error::{Error, Result};

/// A media item's place on a source tape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeEntry {
    pub media: MediaId,
    /// First tape frame.
    pub start: i64,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanPiece {
    pub media: MediaId,
    pub range: (i64, i64),
}

pub fn span_pieces(entries: &[TapeEntry], mark_in: i64, mark_out: i64) -> Vec<SpanPiece> {
    let mut out = Vec::new();
    for e in entries {
        let end = e.start + e.frames;
        let a = mark_in.max(e.start);
        let b = mark_out.min(end);
        if b > a {
            out.push(SpanPiece {
                media: e.media,
                range: (a - e.start, b - e.start),
            });
        }
    }
    out
}

pub fn active_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    match (mark_in, mark_out) {
        (None, None) => None,
        (Some(i), Some(o)) => (o > i).then_some((i, o)),
        (Some(i), None) => {
            let end = entries
                .iter()
                .find(|e| e.start <= i && i < e.start + e.frames)
                .map(|e| e.start + e.frames)?;
            (end > i).then_some((i, end))
        }
        (None, Some(o)) => {
            let frame = o - 1;
            let start = entries
                .iter()
                .find(|e| e.start <= frame && frame < e.start + e.frames)
                .map(|e| e.start)?;
            (o > start).then_some((start, o))
        }
    }
}

pub fn crossing_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    let (i, o) = (mark_in?, mark_out?);
    (span_pieces(entries, i, o).len() > 1).then_some((i, o))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridFile {
    pub media: MediaId,
    pub at: i64,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridCamera {
    pub label: String,
    pub files: Vec<GridFile>,
}

impl GridCamera {
    pub fn file_at(&self, at: i64) -> Option<&GridFile> {
        self.files
            .iter()
            .find(|f| (f.at..f.at + f.frames).contains(&at))
    }
}

pub fn visible(p: &Project, c: &GroupClip) -> i64 {
    p.media(c.media)
        .map_or(0, |m| p.frames_of(m, p.settings.fps))
        - c.head
        - c.tail
}

pub fn entries(p: &Project, media: &[MediaId], fps: Rational) -> Result<Vec<TapeEntry>> {
    let mut out = Vec::new();
    let mut start = 0;
    for &id in media {
        let m = p
            .media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        let frames = p.frames_of(m, fps);
        if frames <= 0 {
            continue;
        }
        out.push(TapeEntry {
            media: id,
            start,
            frames,
        });
        start += frames;
    }
    if out.is_empty() {
        return Err(Error::invalid("no media to show"));
    }
    Ok(out)
}
