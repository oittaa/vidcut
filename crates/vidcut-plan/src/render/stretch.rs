use vidcut_project::error::{Error, Result};
use vidcut_project::model::{Grade, Project};

use super::follow::resolve_grade_follows;
use super::near::near;
use super::plan::{with_expanded, with_prepared};
use super::video::VideoPiece;
use super::video_plan::{cuts_of, lanes_of, pieces_between};

const BLOCK: i64 = 256;

#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    pub from: i64,
    pub pieces: Vec<VideoPiece>,
    pub grade: Option<Grade>,
}

pub fn block_of(frame: i64) -> i64 {
    frame.div_euclid(BLOCK)
}

pub fn stretch(p: &Project, end: i64, frame: i64) -> Result<Stretch> {
    if frame < 0 || frame >= end {
        return Err(Error::invalid(format!("nothing to render at {frame}")));
    }
    let lowered = vidcut_project::nesting::lowered(p);
    let p = lowered.as_ref().unwrap_or(p);
    let first = block_of(frame) * BLOCK;
    let last = (first + BLOCK).min(end);
    let mut more = BLOCK / 4;
    loop {
        let wide = ((first - more).max(0), (last + more).min(end));
        if let Some(found) = between_cuts(p, (first, last), wide, end)? {
            return Ok(found);
        }
        more *= 2;
    }
}

fn between_cuts(
    p: &Project,
    (first, last): (i64, i64),
    (a, b): (i64, i64),
    end: i64,
) -> Result<Option<Stretch>> {
    with_prepared(&near(p, (a, b)), |p| {
        with_expanded(p, |p, within| {
            let lanes = lanes_of(p, within);
            let cuts = cuts_of(p, &lanes, (a, b));
            let inner = &cuts[usize::from(a > 0)..cuts.len() - usize::from(b < end)];
            if inner.len() < 2 {
                return Ok(None);
            }
            let mut pieces = pieces_between((p, within), &lanes, p.height(), inner)?;
            let mut starts = vec![inner[0]];
            starts.extend(pieces.iter().scan(inner[0], |at, piece| {
                *at += piece.frames();
                Some(*at)
            }));
            let known = usize::from(a > 0)..starts.len() - usize::from(b < end);
            let from = known.clone().rfind(|&at| starts[at] <= first);
            let to = known.clone().find(|&at| starts[at] >= last);
            let Some((from, to)) = from.zip(to) else {
                return Ok(None);
            };
            pieces.truncate(to);
            pieces.drain(..from);
            let span = (starts[from], starts[to]);
            let grade = p.timeline_grade().cloned().map(|mut g| {
                resolve_grade_follows(p, &mut g, span, span.0, None);
                g
            });
            Ok(Some(Stretch {
                from: span.0,
                pieces,
                grade,
            }))
        })
    })
}
