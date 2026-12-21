use eframe::egui::{self, Pos2, Vec2};
use vidcut_project::place::{ahead, apply};
use vidcut_project::stabilize::{Matrix, SAME, inverse};
use vidcut_project::window_key::on_pixels;

#[derive(Clone)]
pub(crate) struct Framing {
    pub(crate) windows: [f64; 8],
    pub(crate) frame: [f64; 2],
    pub(crate) origin: Pos2,
    pub(crate) scale: Vec2,
    pub(crate) track: Matrix,
    pub(crate) back: Matrix,
}

pub(crate) fn through(m: &Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    let z = m[6] * x + m[7] * y + m[8];
    let z = if z.abs() < 1e-9 { 1e-9 } else { z };
    [
        (m[0] * x + m[1] * y + m[2]) / z,
        (m[3] * x + m[4] * y + m[5]) / z,
    ]
}

impl Framing {
    pub(crate) fn tracked(&self, track: Option<Matrix>) -> Self {
        let track = track.map_or(SAME, |m| on_pixels(&m, self.frame));
        Self {
            track,
            back: inverse(&track),
            ..self.clone()
        }
    }

    pub(crate) fn screen(&self, q: [f64; 2]) -> Pos2 {
        let [w, h] = self.frame;
        let [qx, qy] = through(&self.track, q);
        let [x, y] = ahead(&self.windows, [qx / w, qy / h]);
        let at = egui::vec2(
            (x + 0.5) as f32 * self.scale.x,
            (y + 0.5) as f32 * self.scale.y,
        );
        self.origin + at
    }

    pub(crate) fn window(&self, p: Pos2) -> [f64; 2] {
        let x = f64::from((p.x - self.origin.x) / self.scale.x) - 0.5;
        let y = f64::from((p.y - self.origin.y) / self.scale.y) - 0.5;
        let [u, v] = apply(&self.windows, [x, y]);
        through(&self.back, [u * self.frame[0], v * self.frame[1]])
    }

    pub(crate) fn per_screen(&self, at: [f64; 2]) -> f64 {
        let a = self.screen(at);
        let b = self.screen([at[0] + 1.0, at[1]]);
        1.0 / f64::from((b - a).length()).max(1e-9)
    }
}
