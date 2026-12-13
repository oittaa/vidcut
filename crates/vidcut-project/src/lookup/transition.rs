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
