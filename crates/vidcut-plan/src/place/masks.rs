use vidcut_project::model::{
    BitmapMask, BlurClipping, BlurFilter, Border, Composition, EffectMask, EffectMaskShape,
    FillMethod, JoinStyle, Mask, MaskChannel, Node, PaintMode, PointOutput, Tool,
};
use vidcut_project::motion::{Area, FollowedPath};

use super::transform::Areas;

#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    Ellipse {
        half: [f64; 2],
        turn: f64,
    },
    Rectangle {
        half: [f64; 2],
        turn: f64,
        corner: f64,
    },
    Polygon {
        points: Vec<[f64; 2]>,
        winding: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Softening {
    Gaussian(f64),
    Boxes { width: f64, count: u32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub outline: Outline,
    pub middle: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskBase {
    pub size: [f64; 2],
    pub round: f64,
    pub turn: f64,
}

pub fn turned([x, y]: [f64; 2], turn: f64) -> [f64; 2] {
    let (s, c) = turn.sin_cos();
    [x * c + y * s, -x * s + y * c]
}

impl MaskBase {
    pub fn whole((w, h): (f64, f64)) -> Self {
        Self {
            size: [w, h],
            round: w,
            turn: 0.0,
        }
    }

    pub fn of(a: &Area, (w, h): (f64, f64)) -> Self {
        let size = [a.size[0] * w, a.size[1] * h];
        Self {
            size,
            round: size[1],
            turn: a.rotation.to_radians(),
        }
    }

    pub fn all(n: &Node, comp: &Composition, (w, h): (f64, f64), areas: &Areas) -> Vec<Self> {
        let Some(c) = n
            .connect
            .as_ref()
            .filter(|c| c.output.unwrap_or_default() == PointOutput::OffsetPosition)
        else {
            return vec![Self::whole((w, h))];
        };
        let Some(a) = comp.pattern(c).and_then(areas) else {
            return Vec::new();
        };
        match c.size {
            true => vec![Self::of(&a, (w, h))],
            false => vec![Self::whole((w, h))],
        }
    }

    pub fn unturned(&self) -> Self {
        Self { turn: 0.0, ..*self }
    }

    pub fn screen(&self, [x, y]: [f64; 2], [mx, my]: [f64; 2]) -> [f64; 2] {
        let [dx, dy] = turned([x - mx, y - my], self.turn);
        [mx + dx, my + dy]
    }

    pub fn own(&self, [x, y]: [f64; 2], [mx, my]: [f64; 2]) -> [f64; 2] {
        let [dx, dy] = turned([x - mx, y - my], -self.turn);
        [mx + dx, my + dy]
    }
}

impl Figure {
    pub const NONE: Self = Self {
        outline: Outline::Polygon {
            points: Vec::new(),
            winding: false,
        },
        middle: [0.0, 0.0],
    };
    const ROUND: u32 = 72;

    pub fn line(&self) -> Vec<[f64; 2]> {
        let at = |[x, y]: [f64; 2], turn: f64| {
            let [dx, dy] = turned([x, y], turn);
            [self.middle[0] + dx, self.middle[1] + dy]
        };
        match &self.outline {
            Outline::Ellipse { half, turn } => (0..=Self::ROUND)
                .map(|i| {
                    let a = f64::from(i) / f64::from(Self::ROUND) * std::f64::consts::TAU;
                    at([half[0] * a.cos(), half[1] * a.sin()], *turn)
                })
                .collect(),
            Outline::Rectangle { half, turn, .. } => [
                [-1.0, -1.0],
                [1.0, -1.0],
                [1.0, 1.0],
                [-1.0, 1.0],
                [-1.0, -1.0],
            ]
            .iter()
            .map(|[x, y]| at([x * half[0], y * half[1]], *turn))
            .collect(),
            Outline::Polygon { points, .. } => {
                let mut out = points.clone();
                out.extend(points.first());
                out
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bitmaping {
    pub from: Option<usize>,
    pub channel: MaskChannel,
    pub range: [f64; 2],
    pub clip: [bool; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shaping {
    pub figures: Vec<Figure>,
    pub bitmap: Option<Bitmaping>,
    pub border: f64,
    pub solid: bool,
    pub level: f64,
    pub invert: bool,
    pub soft: Option<Softening>,
    pub beyond: bool,
    pub paint: PaintMode,
    pub join: JoinStyle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picturing {
    pub from: usize,
    pub channel: MaskChannel,
    pub range: [f64; 2],
    pub clip: [bool; 2],
}

impl Picturing {
    pub(super) fn of(n: &Node, from: usize) -> Self {
        Self {
            from,
            channel: n.mask_channel(),
            range: n.mask_range(),
            clip: n.mask_clip(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Masks {
    pub shapes: Vec<Shaping>,
    pub picture: Option<Picturing>,
}

impl Masks {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.picture.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boxing {
    pub across: f64,
    pub down: f64,
    pub count: u32,
    pub channels: [bool; 4],
    pub border: Border,
}

pub(super) fn boxes_of(filter: BlurFilter, passes: u32) -> Option<u32> {
    match filter {
        BlurFilter::Box => Some(1),
        BlurFilter::Bartlett => Some(2),
        BlurFilter::MultiBox => Some(passes.max(1)),
        BlurFilter::Gaussian | BlurFilter::FastGaussian => None,
    }
}

pub(super) fn box_width(sigma: f64, count: u32) -> f64 {
    sigma * (12.0 / f64::from(count)).sqrt()
}

impl Shaping {
    pub fn figure(m: &Mask, tool: &Tool, b: &MaskBase, (fw, fh): (f64, f64)) -> Figure {
        let [cx, cy] = m.middle();
        let [w, h] = b.size;
        let own = [cx * fw, (1.0 - cy) * fh];
        let turn = m.turn().to_radians() + b.turn;
        let outline = match tool {
            Tool::Ellipse(_) => Outline::Ellipse {
                half: [m.wide() * w / 2.0, m.high() * b.round / 2.0],
                turn,
            },
            Tool::Rectangle(_) => {
                let half = [m.wide() * w / 2.0, m.high() * h / 2.0];
                Outline::Rectangle {
                    half,
                    turn,
                    corner: m.corner() * half[0].min(half[1]),
                }
            }
            _ => Outline::Polygon {
                points: m
                    .points
                    .iter()
                    .map(|p| b.screen(Self::tilted(m, *p, own, (w, h)), own))
                    .collect(),
                winding: m.fill_method == Some(FillMethod::NonZeroWinding),
            },
        };
        Figure {
            outline,
            middle: own,
        }
    }

    pub fn of(m: &Mask, tool: &Tool, (w, h): (f64, f64), bases: &[MaskBase]) -> Self {
        let s = m.soft();
        let soft = (s > 0.0).then(|| match boxes_of(m.filter(), m.passes()) {
            Some(count) => Softening::Boxes {
                width: box_width(Mask::SOFT_BOXES * s * w, count),
                count,
            },
            None => Softening::Gaussian(match m.filter() {
                BlurFilter::Gaussian => Mask::SOFT_GAUSSIAN * s * w,
                _ => Mask::SOFT * s * w,
            }),
        });
        Self {
            figures: bases
                .iter()
                .map(|b| Self::figure(m, tool, b, (w, h)))
                .collect(),
            bitmap: None,
            border: m.border() * w / 2.0,
            solid: m.solid,
            level: m.level(),
            invert: m.invert,
            soft,
            beyond: m.clipping() == BlurClipping::None,
            paint: m.paint(),
            join: match tool {
                Tool::Rectangle(_) => m.join(),
                _ => JoinStyle::Rounded,
            },
        }
    }

    pub fn of_bitmap(b: &BitmapMask, from: Option<usize>, w: f64) -> Self {
        let s = b.soft();
        let soft = (s > 0.0).then(|| match boxes_of(b.filter(), b.passes()) {
            Some(count) => Softening::Boxes {
                width: box_width(Mask::SOFT_BOXES * s * w, count),
                count,
            },
            None => Softening::Gaussian(match b.filter() {
                BlurFilter::Gaussian => Mask::SOFT_GAUSSIAN * s * w,
                _ => Mask::SOFT * s * w,
            }),
        });
        Self {
            figures: Vec::new(),
            bitmap: Some(Bitmaping {
                from,
                channel: b.channel(),
                range: b.range(),
                clip: b.clip(),
            }),
            border: 0.0,
            solid: true,
            level: b.level(),
            invert: b.invert,
            soft,
            beyond: b.clipping() == BlurClipping::None,
            paint: b.paint(),
            join: JoinStyle::Rounded,
        }
    }

    pub fn of_effect_mask(
        m: &EffectMask,
        follow: Option<&FollowedPath>,
        frame: i64,
        (w, h): (f64, f64),
    ) -> Self {
        let soft = (m.soft > 0.0).then_some(Softening::Gaussian(Mask::SOFT_GAUSSIAN * m.soft * w));
        let empty = || Self {
            figures: Vec::new(),
            bitmap: None,
            border: 0.0,
            solid: true,
            level: 1.0,
            invert: m.invert,
            soft,
            beyond: false,
            paint: PaintMode::Merge,
            join: JoinStyle::Rounded,
        };
        let base_center = [m.center[0] * w, m.center[1] * h];
        let base_turn = m.rotation.to_radians();
        let (from, to, scale, turn_delta) = match follow {
            Some(fp) => match fp.params(frame, (w, h), base_center) {
                Some((from, to, s, deg)) => (from, to, s, deg.to_radians()),
                None => return empty(),
            },
            None if m.follow.as_ref().is_some_and(|f| f.active()) => return empty(),
            None => (base_center, base_center, 1.0, 0.0),
        };
        let moved = |[x, y]: [f64; 2]| {
            let [dx, dy] = turned([x - from[0], y - from[1]], turn_delta);
            [to[0] + scale * dx, to[1] + scale * dy]
        };
        let middle = moved(base_center);
        let turn = base_turn + turn_delta;
        let outline = match m.shape {
            EffectMaskShape::Ellipse => Outline::Ellipse {
                half: [0.5 * m.size[0] * w * scale, 0.5 * m.size[1] * h * scale],
                turn,
            },
            EffectMaskShape::Rectangle => Outline::Rectangle {
                half: [0.5 * m.size[0] * w * scale, 0.5 * m.size[1] * h * scale],
                turn,
                corner: 0.0,
            },
            EffectMaskShape::Polygon => Outline::Polygon {
                points: (m.points.iter())
                    .map(|[px, py]| {
                        let [rx, ry] = turned([px * w, py * h], base_turn);
                        moved([base_center[0] + rx, base_center[1] + ry])
                    })
                    .collect(),
                winding: false,
            },
        };
        Self {
            figures: vec![Figure { outline, middle }],
            bitmap: None,
            border: 0.0,
            solid: true,
            level: 1.0,
            invert: m.invert,
            soft,
            beyond: false,
            paint: PaintMode::Merge,
            join: JoinStyle::Rounded,
        }
    }

    pub fn tilted(m: &Mask, [x, y]: [f64; 2], [mx, my]: [f64; 2], (w, h): (f64, f64)) -> [f64; 2] {
        let k = m.scale();
        let [z, tx, ty] = m.tilts().map(f64::to_radians);
        let (qx, qy) = (x * w * k, y * h * k);
        let (sz, cz) = z.sin_cos();
        let (rx, ry) = (qx * cz - qy * sz, qx * sz + qy * cz);
        let (sx, cx) = tx.sin_cos();
        let (sy, cy) = ty.sin_cos();
        [mx + rx * cy + ry * sx * sy, my - ry * cx]
    }
}
