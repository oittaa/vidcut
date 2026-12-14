use crate::render::Placed;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{CompositeMode, Grade, Picture};
use vidcut_project::place::{
    Extent, Level, OnFrame, Shaping, Soft, ahead, anchored, chain, felt, flipped, leaned, no_bars,
    quad_area, sized_back, turn_of, window_back,
};

use super::comp::composed;
use super::effects::Working;
use super::mix::placing_mode;
use super::nodes::Program;
use super::tracker::first_reaching;

pub(super) const LEAST_ZOOM: f64 = 1e-9;

pub(super) const LEAN_OUTSET: f64 = 0.5;
#[derive(Debug, Clone, PartialEq)]
pub struct Placing {
    pub level: Level,
    pub mode: CompositeMode,
    pub effects: Vec<Working>,
    pub composed: Program,
    pub on: OnFrame,
}

fn whole_pixels(part: f64, pixels: f64) -> f64 {
    (part * pixels + 1e-6).floor() / pixels.max(1.0)
}

pub(super) fn level(placed: &Placed, frame: (f64, f64), fitted: [f64; 4], extent: Extent) -> Level {
    let sampled = placed.picture.sampled(placed.source as f64);
    let p = &sampled;
    let [cx, cy, cw, ch] = extent.within(fitted);
    let fitted = placed.mapped_rect(fitted, frame);
    let [_, _, fw, fh] = fitted;
    let (gw, gh) = extent.grid;
    let aspect = (cw * fw * gh) / (ch * fh * gw);
    let aspect = match aspect.is_finite() && aspect > 0.0 {
        true => aspect,
        false => 1.0,
    };
    let plain = p.turn().to_radians().sin_cos();
    let ((sin, cos), [across, down]) = turn_of(plain, aspect);
    let [zx, zy] = p.scale().map(|z| z.max(LEAST_ZOOM));
    let [ax, ay] = p.pivot();
    let sx = if p.flip_horizontal { -1.0 } else { 1.0 };
    let sy = if p.flip_vertical { -1.0 } else { 1.0 };
    let [qx, qy] = anchored(p, fitted);
    let (dx, dy) = (zx * (ax - 0.5) * fw, zy * (ay - 0.5) * fh);
    let (ox, oy) = (
        qx - plain.1 * dx - aspect * plain.0 * dy,
        qy + plain.0 * dx / aspect - plain.1 * dy,
    );
    let (zx, zy) = (zx * across, zy * down);
    let (k, [u0, v0]) = placed
        .zoomed()
        .map_or((1.0, Picture::MIDDLE), |b| (b.size, flipped(p, b.center)));
    let (a, b) = (k * sx * cos / (zx * fw), -k * sx * sin / (zx * fw));
    let (c, d) = (k * sy * sin / (zy * fh), k * sy * cos / (zy * fh));
    let c0 = p.crop;
    let crop = [
        cx + whole_pixels(c0.left, gw) * cw,
        cy + whole_pixels(c0.top, gh) * ch,
        cx + (1.0 - whole_pixels(c0.right, gw)) * cw,
        cy + (1.0 - whole_pixels(c0.bottom, gh)) * ch,
    ];
    let gone = p.scale().contains(&0.0) || crop[0] >= crop[2] || crop[1] >= crop[3];
    let cut = |part: f64, grid: f64, at: f64, open: f64| match whole_pixels(part, grid) > 0.0 {
        true => at,
        false => open,
    };
    let cuts = [
        cut(c0.left, gw, crop[0], 0.0),
        cut(c0.top, gh, crop[1], 0.0),
        cut(c0.right, gw, crop[2], 1.0),
        cut(c0.bottom, gh, crop[3], 1.0),
    ];
    let (mut edge, soft) = Soft::of(cuts, p.softness(), [fw, fh]);
    if gone {
        edge = [1.0, 1.0, 0.0, 0.0];
    }
    let affine = [
        a,
        b,
        u0 - a * ox - b * oy,
        c,
        d,
        v0 - c * ox - d * oy,
        0.0,
        0.0,
    ];
    let (pitch, yaw) = (felt(p.pitch()), felt(p.yaw()));
    let sizing_lean = p
        .input_sizing
        .as_ref()
        .is_some_and(|s| felt(s.values.pitch) != 0.0 || felt(s.values.yaw) != 0.0);
    let back = leaned(affine, [u0, v0], [k * sx, k * sy], pitch, yaw);
    let back = match &p.input_sizing {
        Some(s) => chain(&sized_back(&s.values, frame), &back),
        None => back,
    };
    let back = match placed.follow_back(frame) {
        Some(f) => chain(&f, &back),
        None => back,
    };
    let steadied = placed.steadied();
    Level {
        back: steadied.map_or(back, |s| chain(&back, &s)),
        sized: steadied.map(|_| back),
        shown: crop,
        edge,
        outset: match pitch == 0.0 && yaw == 0.0 && !sizing_lean {
            true => 0.0,
            false => LEAN_OUTSET,
        },
        soft,
        opacity: match gone {
            true => 0.0,
            false => {
                let dissolve = placed.ramp.filter(|r| !r.moved);
                p.opaque() * dissolve.map_or(1.0, |r| r.level(0))
            }
        },
        lens: match p.lens_correction_off {
            true => 0.0,
            false => p
                .distortion()
                .clamp(-Picture::DISTORTION, Picture::DISTORTION),
        },
    }
}

fn reached(
    m: &[f64; 8],
    [x, y]: [f64; 2],
    [u0, v0, u1, v1]: [f64; 4],
    outset: f64,
) -> Option<([f64; 2], f64)> {
    let [a, b, e, c, d, f, g, h] = *m;
    let w = g * x + h * y + 1.0;
    if !w.is_finite() || w.abs() < 1e-12 {
        return None;
    }
    let (u, v) = ((a * x + b * y + e) / w, (c * x + d * y + f) / w);
    if !u.is_finite() || !v.is_finite() {
        return None;
    }
    let (du, dv) = (
        (a - u * g).hypot(b - u * h) / w.abs(),
        (c - v * g).hypot(d - v * h) / w.abs(),
    );
    let cover = [(u - u0) / du, (u1 - u) / du, (v - v0) / dv, (v1 - v) / dv]
        .into_iter()
        .map(|e| (e + 0.5 + outset).clamp(0.0, 1.0))
        .product();
    Some(([u, v], cover))
}

impl Placing {
    pub fn new(placed: &[Placed], frame: (f64, f64), fitted: [f64; 4], pixels: (f64, f64)) -> Self {
        let extent = Extent {
            rect: fitted,
            grid: pixels,
        };
        Self::over(placed, frame, (fitted, pixels), extent)
    }

    pub fn whole(placed: &[Placed], frame: (f64, f64)) -> Self {
        Self::within(placed, frame, Extent::whole(frame))
    }

    pub fn within(placed: &[Placed], frame: (f64, f64), extent: Extent) -> Self {
        Self::over(placed, frame, ([0.0, 0.0, frame.0, frame.1], frame), extent)
    }

    pub fn over(
        placed: &[Placed],
        frame: (f64, f64),
        (fitted, pixels): ([f64; 4], (f64, f64)),
        extent: Extent,
    ) -> Self {
        Self::filled(placed, frame, (fitted, pixels), extent, true)
    }

    pub(super) fn filled(
        placed: &[Placed],
        frame: (f64, f64),
        (fitted, pixels): ([f64; 4], (f64, f64)),
        extent: Extent,
        full: bool,
    ) -> Self {
        let p = &placed[0];
        let [zx, zy] = p.picture.scale_at(p.source as f64);
        let mut own = level(p, frame, fitted, extent);
        let fitted = p.mapped_rect(fitted, frame);
        let unzoomed = p
            .zoomed()
            .map_or(Picture::MIDDLE, |b| flipped(&p.picture, b.center));
        let (fs, ft) = p.follow_scale_turn();
        let on = OnFrame {
            size: [fitted[2] * zx.abs() * fs, fitted[3] * zy.abs() * fs],
            middle: ahead(&own.back, unzoomed),
            turn: p.picture.turn_at(p.source as f64) + ft,
            frame: p.frame,
            held: 0,
            fit: fitted,
            canvas: [frame.0, frame.1],
            back: own.back,
        };
        let windows = window_back(&own.back, fitted, frame);
        let graded =
            |g: Option<&Grade>| g.and_then(|g| Working::graded_at(g, p.source, windows, on));
        let mut effects: Vec<Working> = graded(p.picture.pre_clip_grade.as_ref())
            .into_iter()
            .chain(p.picture.effects.iter().enumerate().filter_map(|(i, e)| {
                let held =
                    (e.freeze_key(p.source)).map_or(0, |k| (p.frame - (p.source - k)).max(0));
                let mut w = Working::of(&e.sampled(p.source as f64), &OnFrame { held, ..on })?;
                if let Some(mask) = e.mask.as_ref().filter(|m| m.on) {
                    let fp = mask
                        .follow
                        .as_ref()
                        .filter(|f| f.active())
                        .and_then(|_| p.effect_follow(i));
                    w.masks.shapes.push(Shaping::of_effect_mask(
                        mask,
                        fp,
                        p.timeline_frame(),
                        frame,
                    ));
                }
                Some(w)
            }))
            .collect();
        effects.extend(match p.overlay {
            Some(node) => (p.picture.grade.as_ref())
                .and_then(|g| Working::overlaid_at(g, node, p.source, windows, on)),
            None => graded(p.picture.grade.as_ref()),
        });
        let [u0, v0, u1, v1] = own.edge;
        let quad = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|c| ahead(own.area(), c));
        let at = p.source as f64;
        let sizing = p.picture.input_sizing.as_ref().map(|s| s.at(at));
        let plain = full
            && p.picture.crop_at(at).is_none()
            && p.picture.channel_at(PictureValue::CropSoftness, at)[0] >= 0.0
            && p.picture.channel_at(PictureValue::Pitch, at)[0] == 0.0
            && p.picture.channel_at(PictureValue::Yaw, at)[0] == 0.0
            && sizing.is_none_or(|s| s.pitch == 0.0 && s.yaw == 0.0);
        if plain && u0 < u1 && v0 < v1 && no_bars(quad, frame) {
            own.edge = [-1.0, -1.0, 2.0, 2.0];
            own.soft = Soft::default();
        }
        let composed = p
            .picture
            .composition
            .as_ref()
            .map_or_else(Program::default, |c| {
                let frame = p.clock.frame(p.source);
                let at = frame - c.start;
                let at_clip = |f: i64| p.clock.frame(p.source - p.frame + f) - c.start;
                let held: Vec<i64> = (c.nodes.iter())
                    .map(|n| {
                        n.freeze_key(at)
                            .map_or(0, |k| first_reaching(p.frame, |f| at_clip(f) >= k))
                    })
                    .collect();
                let sampled = c.sampled(at as f64, frame as f64, pixels);
                composed(&sampled, pixels, (p.frame, frame as f64), &held)
            });
        Self {
            level: own,
            mode: placing_mode(p),
            effects,
            composed,
            on,
        }
    }

    pub fn at(&self, x: f64, y: f64) -> Option<([f64; 2], f64)> {
        let l = &self.level;
        let (uv, source) = reached(&l.back, [x, y], [0.0, 0.0, 1.0, 1.0], l.outset)?;
        let (at, area) = reached(l.area(), [x, y], l.edge, l.outset)?;
        let inside = if l.sized.is_some() { source } else { 1.0 };
        let cover = l.soft.alpha(at) * l.opacity * area * inside;
        (cover > 0.0).then_some((uv, cover))
    }

    pub fn step(&self) -> [f64; 4] {
        let [a, b, _, c, d, _, _, _] = self.level.back;
        [a, b, c, d]
    }

    pub fn share(&self, (w, h): (f64, f64)) -> f64 {
        let l = &self.level;
        let [u0, v0, u1, v1] = l.edge;
        let [a, b, _, c, d, _, g, k] = *l.area();
        let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|p| ahead(l.area(), p));
        let quad = if g == 0.0 && k == 0.0 {
            (u1 - u0) * (v1 - v0) / (a * d - b * c).abs()
        } else {
            quad_area(corners).unwrap_or(0.0)
        };
        let boxed = self.bounds((w, h)).map_or(0.0, |[x0, y0, x1, y1]| {
            f64::from(x1 - x0) * f64::from(y1 - y0)
        });
        (quad.min(boxed) / (w * h)).clamp(0.0, 1.0)
    }

    pub fn bounds(&self, (w, h): (f64, f64)) -> Option<[u32; 4]> {
        let [u0, v0, u1, v1] = self.level.edge;
        let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|c| ahead(self.level.area(), c));
        let mut out = [0.0, 0.0, w, h];
        if corners.iter().all(|c| c[0].is_finite() && c[1].is_finite()) {
            let xs = corners.map(|c| c[0]);
            let ys = corners.map(|c| c[1]);
            let lo = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min) - 1.0;
            let hi = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max) + 1.0;
            out = [
                lo(xs).max(0.0),
                lo(ys).max(0.0),
                hi(xs).min(w),
                hi(ys).min(h),
            ];
        }
        let [x0, y0, x1, y1] = out.map(|v| v.clamp(0.0, w.max(h)));
        let (x0, y0) = (x0.floor() as u32, y0.floor() as u32);
        let (x1, y1) = (x1.ceil().min(w) as u32, y1.ceil().min(h) as u32);
        (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
    }
}
