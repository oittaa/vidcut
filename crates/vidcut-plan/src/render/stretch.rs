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

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Clip, Media, Settings, Timeline, Track, TrackKind, Transition};

    fn test_media(id: &str) -> Media {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "path": format!("{id}.mp4"),
            "name": id,
            "size": 100,
            "mtime_ns": 0,
            "info": {
                "format": "mp4",
                "duration": 30.0,
                "start_time": 0.0,
                "video": {
                    "codec": "h264",
                    "width": 1920,
                    "height": 1080,
                    "sar": [1, 1],
                    "pix_fmt": "yuv420p",
                    "fps": "24",
                    "vfr": false,
                    "first_pts": 0.0,
                    "duration": 30.0,
                    "rotation": 0,
                },
                "audio": [],
            },
        }))
        .unwrap()
    }

    #[test]
    fn stretch_rejects_out_of_range_frames() {
        let p = Project::new(Settings::default());
        assert!(stretch(&p, 100, -1).is_err());
        assert!(stretch(&p, 100, 100).is_err());
    }

    #[test]
    fn stretch_matches_full_flatten_across_block_boundary_transition() {
        let mut p = Project::new(Settings::default());
        p.media.push(test_media("m1"));
        p.media.push(test_media("m2"));
        let c1 = Clip {
            id: "c1".into(),
            media: "m1".into(),
            start: 0,
            duration: 260,
            source_in: 0,
            video: true,
            enabled: true,
            ..Clip::default()
        };
        let c2 = Clip {
            id: "c2".into(),
            media: "m2".into(),
            start: 260,
            duration: 340,
            source_in: 0,
            video: true,
            enabled: true,
            ..Clip::default()
        };
        let dissolve = Transition {
            id: "x1".into(),
            from: Some("c1".into()),
            to: Some("c2".into()),
            before: 12,
            after: 12,
            otio: serde_json::json!({"transition_type": "SMPTE_Dissolve"}).into(),
        };
        p.tracks = vec![Track {
            clips: vec![c1, c2].into(),
            transitions: vec![dissolve].into(),
            ..Track::new("v1", TrackKind::Video)
        }]
        .into();
        p.timelines = vec![Timeline {
            id: "t1".into(),
            name: "Main".into(),
            ..Timeline::default()
        }]
        .into();
        p.recent = vec!["t1".into()];
        let end = p.end();
        let full = crate::render::flatten_video(&p, 0, end).unwrap().video;
        for at in [0, 248, 256, 260, 272, 512] {
            let s = stretch(&p, end, at).unwrap();
            let len: i64 = s.pieces.iter().map(VideoPiece::frames).sum();
            assert!(s.from <= at && at < s.from + len);
            let expected = crate::render::video_span(&p, s.from, s.from + len).unwrap();
            assert_eq!(s.pieces, expected);
        }
        assert!(full.len() >= 2);
    }
}
