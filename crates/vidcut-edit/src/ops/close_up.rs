use vidcut_base::error::{Error, Result};
use vidcut_project::analysis::Found;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Picture, Project, Subject, Timed, TrackKind};

use super::{Placed, place, track_above, tracks};
use vidcut_project::lookup::unlocked;

const SECONDS: f64 = 5.0;
const NO_FACE_ZOOM: f64 = 2.0;
const ROOM: f64 = 1.1;
pub(crate) const FACE_ZOOM: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    pub zoom: f64,
    pub position: [f64; 2],
}

pub fn target(p: &Project, sheet_id: &SheetId, playhead: i64) -> Result<Option<Timed>> {
    let (mark_in, mark_out) = (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out);
    let at = mark_in.or(mark_out.map(|o| o - 1)).unwrap_or(playhead);
    let found = (p.tracks_of(sheet_id, TrackKind::Video).into_iter().rev()).find_map(|i| {
        let ci = p.tracks(sheet_id).at(i).clip_at(at)?;
        let c = p.tracks(sheet_id).at(i).clips.at(ci);
        let made = c.generator().is_some() || c.title().is_some() || c.is_adjustment();
        (c.enabled && c.video && !made).then_some((i, ci))
    });
    let Some((ti, ci)) = found else {
        return Ok(None);
    };
    let mut clip = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
    let (start, end) = match (mark_in, mark_out) {
        (Some(a), Some(b)) => (a, b.min(clip.end() + p.handles(&clip).1)),
        (Some(a), None) => (a, clip.end()),
        (None, Some(b)) => (clip.start, b.min(clip.end())),
        (None, None) => (
            playhead,
            (playhead + p.fps().secs_to_frames(SECONDS)).min(clip.end()),
        ),
    };
    let start = start.max(clip.start);
    if start >= end {
        return Err(Error::invalid("the marks hold no frame of the clip"));
    }
    clip.move_head(start - clip.start);
    clip.duration = end - start;
    Ok(Some(clip))
}

pub fn framing(faces: &[Found], fit: [f64; 4], [w, h]: [f64; 2], zoom: f64) -> Framing {
    let least = f64::from(vidcut_project::motion::Join::of(Subject::Face).start);
    let [fx, fy, fw, fh] = fit;
    let inside = |&[x0, y0, x1, y1]: &[f64; 4]| x0 >= 0.0 && y0 >= 0.0 && x1 <= 1.0 && y1 <= 1.0;
    let boxes: Vec<[f64; 4]> = faces
        .iter()
        .filter(|f| f64::from(f.score) >= least)
        .map(|f| {
            let ([u, v], [a, b]) = (f.center.map(f64::from), f.size.map(f64::from));
            [u - a / 2.0, v - b / 2.0, u + a / 2.0, v + b / 2.0]
        })
        .filter(inside)
        .map(|[x0, y0, x1, y1]| {
            [
                (fx + x0 * fw) / w,
                (fy + y0 * fh) / h,
                (fx + x1 * fw) / w,
                (fy + y1 * fh) / h,
            ]
        })
        .filter(inside)
        .collect();
    if boxes.is_empty() {
        return Framing {
            zoom: NO_FACE_ZOOM,
            position: [0.5; 2],
        };
    }
    let low = |i: usize| boxes.iter().map(|b| b[i]).fold(f64::INFINITY, f64::min);
    let high = |i: usize| boxes.iter().map(|b| b[i]).fold(f64::NEG_INFINITY, f64::max);
    let ([x0, y0], [x1, y1]) = ([low(0), low(1)], [high(2), high(3)]);
    let zoom = zoom.min(1.0 / ((x1 - x0).max(y1 - y0) * ROOM)).max(1.0);
    let place = |lo: f64, hi: f64, size: f64| {
        let limit = ((zoom - 1.0) / 2.0).min(Picture::REACH);
        0.5 + (zoom * (0.5 - (lo + hi) / 2.0) / size).clamp(-limit, limit)
    };
    Framing {
        zoom,
        position: [place(x0, x1, fw / w), place(y0, y1, fh / h)],
    }
}

pub fn close_up(
    p: &mut Project,
    sheet_id: &SheetId,
    mut clip: Timed,
    framing: Framing,
) -> Result<Placed> {
    let reference = std::mem::replace(&mut clip.id, p.alloc_clip_id());
    let (start, end) = (clip.start, clip.end());
    clip.audio = None;
    clip.effects = None;
    clip.link = None;
    for m in &mut clip.markers {
        m.id = p.alloc_marker_id();
    }
    let grade = clip.picture.as_ref().and_then(|x| x.grade.clone());
    clip.picture = vidcut_project::lookup::picture::checked(&Picture {
        zoom: Some([framing.zoom; 2]),
        position: Some(framing.position),
        grade,
        ..Picture::default()
    })?;
    let video = p.tracks_of(sheet_id, TrackKind::Video).len();
    let to = track_above(p, sheet_id, start, end);
    for _ in video..p.tracks_of(sheet_id, TrackKind::Video).len() {
        tracks::add_index(p, sheet_id, TrackKind::Audio);
    }
    unlocked(p, sheet_id, to)?;
    let (id, track) = (clip.id, p.tracks(sheet_id).at(to).place());
    place(p, sheet_id, to, clip);
    *p.marks_mut(sheet_id) = Default::default();
    Ok(Placed {
        clip: id,
        track,
        reference,
        playhead: end,
    })
}
