use crate::model::{Align, PictureTransition, Project};

const SMOOTH_CUT_SECONDS: f64 = 0.2;

pub fn default_length(p: &Project, kind: &PictureTransition) -> i64 {
    let seconds = match kind {
        PictureTransition::SmoothCut { .. } => SMOOTH_CUT_SECONDS,
        _ => 1.0,
    };
    (p.fps().as_f64() * seconds).round().max(1.0) as i64
}

pub fn default_audio_length(p: &Project) -> i64 {
    (p.fps().as_f64() * 1.0).round().max(1.0) as i64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Length(i64, Align),
    Sides(i64, i64),
}

pub fn track_transition<'a>(
    p: &Project,
    track: crate::model::TrackView<'a>,
    at: i64,
) -> Option<&'a crate::model::Transition> {
    if !matches!(
        track.kind,
        crate::model::TrackKind::Video | crate::model::TrackKind::Audio
    ) {
        return None;
    }
    let mut near = crate::transitions::placed_in(p, track, (at, at)).into_iter();
    near.find(|x| x.0 == at).map(|x| x.1)
}

pub fn transition_span(
    p: &Project,
    track: crate::model::TrackView<'_>,
    at: i64,
) -> Option<(i64, i64)> {
    track_transition(p, track, at).map(|x| (at - x.before, at + x.after))
}
