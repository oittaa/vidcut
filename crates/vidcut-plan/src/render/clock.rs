use vidcut_project::time::Rational;

use super::VideoPiece;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub origin: f64,
    frame: f64,
}

impl Clock {
    pub fn of(fps: Rational, origin: f64, per_frame: Rational) -> Self {
        let frame = fps.frames_to_secs(1) * per_frame.den() as f64 / per_frame.num() as f64;
        Self { origin, frame }
    }

    pub fn of_piece(piece: &VideoPiece, fps: Rational) -> Option<Self> {
        match piece {
            VideoPiece::Source {
                origin, per_frame, ..
            } => Some(Self::of(fps, *origin, *per_frame)),
            _ => None,
        }
    }

    pub fn target(self, pos: i64) -> f64 {
        self.origin + (pos as f64 - 0.5) * self.frame
    }
}
