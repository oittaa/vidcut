use super::Source;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, ClipId, MarkPair, MarkPart, Marks, Project};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub video: (i64, i64),
    pub audio: (i64, i64),
}

impl Parts {
    pub(crate) fn filled(self) -> Parts {
        let a = self.audio.0.max(self.video.0);
        Parts {
            video: self.video,
            audio: (a, self.audio.1.min(self.video.1).max(a)),
        }
    }
}

pub fn spanned(marks: &Marks) -> Marks {
    let span = marks.span();
    Marks {
        mark_in: span.mark_in,
        mark_out: span.mark_out,
        audio: None,
    }
}

pub fn for_fill(sources: &mut [Source]) {
    for s in sources {
        if let Some(parts) = s.parts {
            s.range = parts.video;
            s.parts = Some(parts.filled());
        }
    }
}

pub fn trim(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    sources: &[Source],
    timeline: &Marks,
) -> Vec<ClipId> {
    let mut kept = Vec::with_capacity(ids.len());
    for id in ids {
        let Some((ti, ci)) = p.find_clip(sheet_id, id) else {
            continue;
        };
        let c = &p.tracks(sheet_id).at(ti).clips[ci];
        let part = match c.video {
            true => MarkPart::Video,
            false => MarkPart::Audio,
        };
        let source = sources
            .iter()
            .filter(|s| {
                s.compound.is_none()
                    && s.generator.is_none()
                    && s.media == c.media().unwrap_or_default()
            })
            .find_map(|s| s.parts)
            .map(|x| match part {
                MarkPart::Video => x.video,
                MarkPart::Audio => x.audio,
            });
        let time = timeline.audio.is_some().then(|| timeline.of(part));
        let (lo, hi) = bounds(c, source, time);
        if (lo, hi) == (c.start, c.end()) {
            kept.push(id);
            continue;
        }
        if lo >= hi {
            p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
            continue;
        }
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        let by = lo - c.start;
        c.move_head(by);
        c.duration = hi - c.start;
        kept.push(id);
    }
    kept
}

fn bounds(c: &Clip, source: Option<(i64, i64)>, time: Option<MarkPair>) -> (i64, i64) {
    let (mut lo, mut hi) = (c.start, c.end());
    if let Some((a, b)) = source
        && let Some(speed) = c.constant_speed().filter(|s| *s > 0.0)
    {
        let at = |s: i64| c.start + ((s - c.source_in) as f64 / speed).floor() as i64;
        (lo, hi) = (lo.max(at(a)), hi.min(at(b)));
    }
    if let Some(t) = time {
        (lo, hi) = (
            lo.max(t.mark_in.unwrap_or(lo)),
            hi.min(t.mark_out.unwrap_or(hi)),
        );
    }
    (lo, hi)
}
