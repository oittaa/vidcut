use vidcut_core::place::Level;

use super::super::Gpu;
use super::{Texture, Views, draw_step, float_bytes};

#[derive(Clone, Copy, PartialEq)]
pub(in super::super) struct ResampleSpec {
    map: [f64; 4],
    pub(in super::super) origin: [i32; 2],
    pub(in super::super) dst: (u32, u32),
    src: (u32, u32),
    pub(super) spans: [f64; 2],
    pub(super) kind: u32,
    turns: u32,
    level: u32,
    copy_alpha: bool,
}

impl ResampleSpec {
    fn build(
        map: [f64; 4],
        upright: (u32, u32),
        box_xy: [i32; 4],
        (kernel, halvings, turns, copy_alpha): (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let kind = super::super::kernel_kind(kernel);
        if kind == 0 || upright.0 == 0 || upright.1 == 0 {
            return None;
        }
        let spans = [
            map[0].abs() * f64::from(upright.0),
            map[2].abs() * f64::from(upright.1),
        ];
        if !spans[0].is_finite() || !spans[1].is_finite() || spans[0] <= 0.0 || spans[1] <= 0.0 {
            return None;
        }
        let widens = (kernel & super::super::WIDENS) != 0;
        let needed = if widens {
            if (spans[0] - 1.0).abs() > 1e-4 || (spans[1] - 1.0).abs() > 1e-4 {
                true
            } else {
                let tx = (map[0] * 0.5 + map[1]) * f64::from(upright.0) - 0.5;
                let ty = (map[2] * 0.5 + map[3]) * f64::from(upright.1) - 0.5;
                (tx - tx.round()).abs() > 1e-3 || (ty - ty.round()).abs() > 1e-3
            }
        } else {
            spans[0].max(spans[1]) < 1.0
        };
        if !needed {
            return None;
        }
        let div = if kind == super::super::RESIZE {
            8.0
        } else {
            4.0
        };
        let level = (spans[0].max(spans[1]) / div)
            .log2()
            .ceil()
            .clamp(0.0, f64::from(halvings)) as u32;
        let scale = 1u32.checked_shl(level)?;
        if !upright.0.is_multiple_of(scale) || !upright.1.is_multiple_of(scale) {
            return None;
        }
        let src = (upright.0 / scale, upright.1 / scale);
        let [x0, y0, x1, y1] = box_xy;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let dst = ((x1 - x0) as u32, (y1 - y0) as u32);
        if dst.0 > max_tex || dst.1 > max_tex || src.1 > max_tex {
            return None;
        }
        Some(Self {
            map,
            origin: [x0, y0],
            dst,
            src,
            spans,
            kind,
            turns,
            level,
            copy_alpha,
        })
    }

    pub(in super::super) fn of_level(
        level: &Level,
        upright: (u32, u32),
        bounds: [i32; 4],
        how: (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let [a, b, e, c, d, f, g, h] = level.back;
        if level.lens != 0.0
            || b.abs() > 1e-12
            || c.abs() > 1e-12
            || g.abs() > 1e-12
            || h.abs() > 1e-12
            || a.abs() <= 1e-12
            || d.abs() <= 1e-12
        {
            return None;
        }
        let pad = level.outset.max(0.0).ceil() + 2.0;
        let (xa, xb) = (-e / a, (1.0 - e) / a);
        let (ya, yb) = (-f / d, (1.0 - f) / d);
        let x0 = ((xa.min(xb) - pad).floor() as i32).max(bounds[0]);
        let y0 = ((ya.min(yb) - pad).floor() as i32).max(bounds[1]);
        let x1 = ((xa.max(xb) + pad).ceil() as i32).min(bounds[2]);
        let y1 = ((ya.max(yb) + pad).ceil() as i32).min(bounds[3]);
        Self::build([a, e, d, f], upright, [x0, y0, x1, y1], how, max_tex)
    }

    pub(in super::super) fn of_rect(
        place: [f64; 4],
        upright: (u32, u32),
        size: (u32, u32),
        how: (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let [px, py, pw, ph] = place;
        if pw <= 1e-6 || ph <= 1e-6 {
            return None;
        }
        let x0 = ((px - 2.0).floor() as i32).max(0);
        let y0 = ((py - 2.0).floor() as i32).max(0);
        let x1 = ((px + pw + 2.0).ceil() as i32).min(size.0 as i32);
        let y1 = ((py + ph + 2.0).ceil() as i32).min(size.1 as i32);
        Self::build(
            [1.0 / pw, -px / pw, 1.0 / ph, -py / ph],
            upright,
            [x0, y0, x1, y1],
            how,
            max_tex,
        )
    }

    fn bytes(&self) -> Vec<u8> {
        let scale = f64::from(1u32 << self.level);
        let mut out = float_bytes(&[
            self.map[0],
            self.map[1],
            self.map[2],
            self.map[3],
            f64::from(self.origin[0]),
            f64::from(self.origin[1]),
            self.spans[0],
            self.spans[1],
            f64::from(self.src.0),
            f64::from(self.src.1),
            0.0,
            0.0,
            scale,
            0.0,
            0.0,
            0.0,
        ]);
        for v in [
            self.kind,
            self.turns,
            self.level,
            u32::from(self.copy_alpha),
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

#[derive(Default)]
pub(in super::super) struct ResampleScratch {
    horiz: Option<Texture>,
    out: Option<Texture>,
}

impl ResampleScratch {
    pub(in super::super) fn resample(
        &mut self,
        gpu: &Gpu,
        src: &wgpu::TextureView,
        spec: &ResampleSpec,
        encoder: &mut wgpu::CommandEncoder,
    ) -> &Texture {
        let h_size = (spec.dst.0, spec.src.1);
        if self
            .horiz
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != h_size)
        {
            self.horiz = Some(Texture::new(gpu, h_size));
        }
        if self
            .out
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != spec.dst)
        {
            self.out = Some(Texture::new(gpu, spec.dst));
        }
        let horiz = self.horiz.as_ref().expect("made above");
        let out = self.out.as_ref().expect("made above");
        let bytes = spec.bytes();
        let pipes = gpu.blur();
        draw_step(
            gpu,
            (&pipes.resample_h, &bytes),
            Views::same(src),
            &horiz.view,
            encoder,
        );
        draw_step(
            gpu,
            (&pipes.resample_v, &bytes),
            Views::with(&horiz.view, src),
            &out.view,
            encoder,
        );
        out
    }

    pub(in super::super) fn view(&self) -> Option<&wgpu::TextureView> {
        self.out.as_ref().map(|t| &t.view)
    }

    pub(in super::super) fn clear(&mut self) {
        self.horiz = None;
        self.out = None;
    }
}

pub(in super::super) fn resample_direct(
    gpu: &Gpu,
    horiz: &mut Option<Texture>,
    src: &wgpu::TextureView,
    to: &wgpu::TextureView,
    spec: &ResampleSpec,
    encoder: &mut wgpu::CommandEncoder,
) {
    let h_size = (spec.dst.0, spec.src.1);
    if horiz
        .as_ref()
        .is_none_or(|t| (t.texture.width(), t.texture.height()) != h_size)
    {
        *horiz = Some(Texture::new(gpu, h_size));
    }
    let mid = horiz.as_ref().expect("made above");
    let bytes = spec.bytes();
    let pipes = gpu.blur();
    draw_step(
        gpu,
        (&pipes.resample_h, &bytes),
        Views::same(src),
        &mid.view,
        encoder,
    );
    draw_step(
        gpu,
        (&pipes.resample_v, &bytes),
        Views::with(&mid.view, src),
        to,
        encoder,
    );
}
