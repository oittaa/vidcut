use crate::model::{EffectKind, EffectValue, VignetteMode};

use super::level::frame_back;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnFrame {
    pub size: [f64; 2],
    pub middle: [f64; 2],
    pub turn: f64,
    pub frame: i64,
    pub held: i64,
    pub fit: [f64; 4],
    pub canvas: [f64; 2],
    pub back: [f64; 8],
}

impl OnFrame {
    const EXACT: f64 = 1e-6;

    pub fn plain((w, h): (f64, f64), frame: i64) -> Self {
        Self {
            size: [w, h],
            middle: [w / 2.0, h / 2.0],
            turn: 0.0,
            frame,
            held: 0,
            fit: [0.0, 0.0, w, h],
            canvas: [w, h],
            back: frame_back((w, h)),
        }
    }

    pub fn with_held(self, held: i64) -> Self {
        Self { held, ..self }
    }

    pub fn grid_point(&self, [px, py]: [f64; 2]) -> [f64; 2] {
        let ([w, h], [mx, my]) = (self.size, self.middle);
        let (ax, ay) = ((px - 0.5) * w, (0.5 - py) * h);
        let (sin, cos) = self.turn.to_radians().sin_cos();
        [mx + cos * ax + sin * ay, my - sin * ax + cos * ay]
    }

    pub fn grid_place(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let ([w, h], [mx, my]) = (self.size, self.middle);
        let (dx, dy) = (x - mx, y - my);
        let (sin, cos) = self.turn.to_radians().sin_cos();
        let (ax, ay) = (cos * dx - sin * dy, sin * dx + cos * dy);
        (w != 0.0 && h != 0.0).then(|| [0.5 + ax / w, 0.5 - ay / h])
    }

    pub fn zoom(&self) -> [f64; 2] {
        let [w, h] = self.size;
        let [_, _, fw, fh] = self.fit;
        [(w, fw), (h, fh)].map(|(n, d)| if d > 0.0 { n / d } else { 1.0 })
    }

    pub fn cells(&self) -> [f64; 2] {
        let [_, _, fw, fh] = self.fit;
        [fw, fh].map(|v| (v - Self::EXACT).ceil())
    }

    pub fn shape_middle(&self) -> [f64; 2] {
        let [x, y, fw, fh] = self.fit;
        [x + fw / 2.0, y + fh / 2.0]
    }

    pub fn shape_point(&self, [cx, cy]: [f64; 2]) -> [f64; 2] {
        let ([w, h], [mx, my]) = (self.cells(), self.shape_middle());
        [mx + (cx - 0.5) * w, my + (0.5 - cy) * h]
    }

    pub fn shape_place(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let ([w, h], [mx, my]) = (self.cells(), self.shape_middle());
        (w > 0.0 && h > 0.0).then(|| [0.5 + (x - mx) / w, 0.5 - (y - my) / h])
    }

    pub fn point_of(&self, kind: &EffectKind) -> Option<(EffectValue, [f64; 2])> {
        let value = point_value(kind)?;
        let at = match kind {
            EffectKind::MosaicBlur(m) => self.grid_point(m.place()),
            EffectKind::Vignette(v) => self.shape_point(v.middle()),
            _ => return None,
        };
        Some((value, at))
    }

    pub fn place_of(&self, kind: &EffectKind, at: [f64; 2]) -> Option<[f64; 2]> {
        point_value(kind)?;
        match kind {
            EffectKind::MosaicBlur(_) => self.grid_place(at),
            EffectKind::Vignette(_) => self.shape_place(at),
            _ => None,
        }
    }
}

pub fn point_value(kind: &EffectKind) -> Option<EffectValue> {
    match kind {
        EffectKind::MosaicBlur(_) => Some(EffectValue::Position),
        EffectKind::Vignette(v) if v.mode() == VignetteMode::Advanced => Some(EffectValue::Center),
        _ => None,
    }
}
