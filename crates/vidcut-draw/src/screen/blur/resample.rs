use std::sync::PoisonError;

use vidcut_project::lru::Lru;
use vidcut_project::place::Level;

use super::super::Gpu;
use super::{Texture, Views, draw_step, float_bytes};

pub(super) const RESAMPLE_TABLES_KEPT: usize = 32;

const MODE_OUT_Y: u32 = 1;

const MODE_READ_Y: u32 = 2;

const MODE_SINGLE: u32 = 4;

const MODE_SWAPPED: u32 = 8;

const MAX_WINDOW: usize = 40;

#[derive(Clone, Copy, PartialEq)]
pub(in super::super) struct ResampleSpec {
    map: [f64; 4],
    pub(in super::super) origin: [i32; 2],
    pub(in super::super) dst: (u32, u32),
    upright: (u32, u32),
    pub(super) spans: [f64; 2],
    pub(super) kind: u32,
    turns: u32,
    level: u32,
    pub(super) swapped: bool,
    copy_alpha: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct TableKey {
    map: [u64; 4],
    origin: [i32; 2],
    dst: (u32, u32),
    upright: (u32, u32),
    spans: [u64; 2],
    kind: u32,
    turns: u32,
    level: u32,
    swapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResamplePlan {
    SingleX,
    SingleY,
    XFirst((u32, u32)),
    YFirst((u32, u32)),
}

#[derive(Clone, Copy)]
pub(super) struct TableLayout {
    x_offset: u32,
    x_stride: u32,
    y_offset: u32,
    y_stride: u32,
    plan: ResamplePlan,
}

pub(super) type ResampleTables = Lru<TableKey, (TableLayout, wgpu::Buffer), RESAMPLE_TABLES_KEPT>;

struct AxisTable {
    words: Vec<u32>,
    stride: u32,
    all_unit: bool,
}

fn kernel_lobes(kind: u32) -> f32 {
    match kind {
        1 | 5 => 2.0,
        2 => 3.0,
        3 | 6 => 4.0,
        7 => 1.5,
        8 => 1.0,
        9 => 0.5,
        _ => 4.0,
    }
}

fn weight(x: f32, kind: u32) -> f32 {
    let a = x.abs();
    if kind == 1 {
        let k = -0.5_f32;
        if a < 1.0 {
            return ((k + 2.0) * a - (k + 3.0)) * a * a + 1.0;
        }
        if a < 2.0 {
            return ((k * a - 5.0 * k) * a + 8.0 * k) * a - 4.0 * k;
        }
        return 0.0;
    }
    if kind == 5 {
        if a < 1.0 {
            return ((7.0 / 6.0) * a - 2.0) * a * a + 8.0 / 9.0;
        }
        if a < 2.0 {
            return (((-7.0 / 18.0) * a + 2.0) * a - 10.0 / 3.0) * a + 16.0 / 9.0;
        }
        return 0.0;
    }
    if kind == 6 {
        if a < 1e-5 {
            return 1.0;
        }
        if a >= 4.0 {
            return 0.0;
        }
        let t = std::f32::consts::PI * a;
        return (t.sin() / t) * (0.5 + 0.5 * (t / 4.0).cos());
    }
    if kind == 7 {
        if a < 0.5 {
            return 0.75 - a * a;
        }
        if a < 1.5 {
            let d = 1.5 - a;
            return 0.5 * d * d;
        }
        return 0.0;
    }
    if kind == 8 {
        return (1.0 - a).max(0.0);
    }
    if kind == 9 {
        if a < 0.5 {
            return 1.0;
        }
        if a == 0.5 {
            return 0.5;
        }
        return 0.0;
    }
    let lobes = if kind == 2 { 3.0_f32 } else { 4.0_f32 };
    if a < 1e-5 {
        return 1.0;
    }
    if a >= lobes {
        return 0.0;
    }
    let t = std::f32::consts::PI * a;
    lobes * t.sin() * (t / lobes).sin() / (t * t)
}

fn tapered(d: f32, shrink: f32) -> f32 {
    if d >= 8.0 {
        return 0.0;
    }
    let t = std::f32::consts::PI * d;
    let low = if d < 1e-5 {
        1.0
    } else {
        (shrink * t).sin() / (shrink * t)
    };
    shrink * low * (0.5 + 0.5 * (t / 8.0).cos())
}

fn resize_weight(x: f32, shrink: f32) -> f32 {
    let a = x.abs() * 2.0;
    let k = a.floor();
    let t0 = tapered(k * 0.5, shrink);
    let t1 = tapered((k + 1.0) * 0.5, shrink);
    t0 + (t1 - t0) * (a - k)
}

fn axis_whole_pixels(
    (dst_len, origin): (u32, i32),
    (slope, offset): (f64, f64),
    upright_dim: u32,
    span: f64,
) -> bool {
    if (span - 1.0).abs() > 1e-4 || dst_len == 0 {
        return false;
    }
    let at = |idx: u32| {
        let px = f64::from(origin) + f64::from(idx) + 0.5;
        (slope * px + offset) * f64::from(upright_dim) - 0.5
    };
    let t0 = at(0);
    let k0 = t0.round();
    if (t0 - k0).abs() > 1e-3 {
        return false;
    }
    let k1 = k0 + slope.signum() * f64::from(dst_len - 1);
    (at(dst_len - 1) - k1).abs() <= 1e-3
}

fn build_axis(
    (dst_len, origin): (u32, i32),
    (slope, offset): (f64, f64),
    (upright_dim, level, span, kind, flip): (u32, u32, f64, u32, bool),
) -> AxisTable {
    let scale_u = 1u32 << level;
    let scale = scale_u as f32;
    let size = upright_dim as f32 / scale;
    let mip = (upright_dim >> level).max(1) as i32;
    let exact_mip = upright_dim.is_multiple_of(scale_u);
    let half = 0.5_f32 / size;
    let slope_f = slope as f32;
    let offset_f = offset as f32;
    let origin_f = origin as f32;
    let shrink = 1.0_f32 / ((span as f32) / scale).max(1.0_f32);
    let lobes = kernel_lobes(kind);
    let wide = ((span as f32) / scale).clamp(1.0_f32, 4.0_f32);
    let reach = (lobes * wide).ceil() as i32;
    let lo = if kind == 9 { -reach } else { 1 - reach };
    let whole_axis =
        level == 0 && axis_whole_pixels((dst_len, origin), (slope, offset), upright_dim, span);

    let mut raw: Vec<(i32, usize, [f32; MAX_WINDOW])> = Vec::with_capacity(dst_len as usize);
    let mut max_count = 1usize;
    let mut all_unit = true;

    for idx in 0..dst_len {
        let t = if whole_axis {
            let px = f64::from(origin) + f64::from(idx) + 0.5;
            ((slope * px + offset) * f64::from(upright_dim) - 0.5).round() as f32
        } else {
            let px = origin_f + idx as f32 + 0.5;
            let u = slope_f * px + offset_f;
            u * size - 0.5
        };
        let fl = t.floor();
        let base = fl as i32;
        let f = t - fl;
        let mut taps = [(0i32, 0.0_f32); 34];
        let mut n_taps = 0usize;
        let mut total = 0.0_f32;
        if kind == 4 {
            for i in 0..16 {
                let w = resize_weight((i - 7) as f32 - f, shrink);
                total += w;
                if w.abs() >= 1e-6 {
                    taps[n_taps] = (base + i - 7, w);
                    n_taps += 1;
                }
            }
        } else {
            for i in lo..=reach {
                let w = weight((i as f32 - f) / wide, kind);
                if w.abs() >= 1e-6 {
                    total += w;
                    taps[n_taps] = (base + i, w);
                    n_taps += 1;
                }
            }
        }
        let mut acc = [0.0_f32; MAX_WINDOW];
        let mut min_p = mip - 1;
        let mut max_p = 0i32;
        let mut any = false;
        let inv = if total.abs() >= 1e-12 {
            1.0 / total
        } else {
            0.0
        };
        let mut contrib = [(0i32, 0.0_f32); 68];
        let mut n_contrib = 0usize;
        for &(k, w) in &taps[..n_taps] {
            let wn = w * inv;
            if exact_mip {
                let c = k.clamp(0, mip - 1);
                let p = if flip { mip - 1 - c } else { c };
                min_p = min_p.min(p);
                max_p = max_p.max(p);
                any = true;
                contrib[n_contrib] = (p, wn);
                n_contrib += 1;
            } else if mip == 1 {
                min_p = 0;
                max_p = 0;
                any = true;
                contrib[n_contrib] = (0, wn);
                n_contrib += 1;
            } else {
                let q = ((k as f32 + 0.5) / size).max(half).min(1.0 - half);
                let sq = if flip { 1.0 - q } else { q };
                let tc = sq * size - 0.5;
                let f0 = tc.floor();
                let i0 = (f0 as i32).clamp(0, mip - 1);
                let i1 = (f0 as i32 + 1).clamp(0, mip - 1);
                let frac = (tc - f0).clamp(0.0, 1.0);
                let w0 = wn * (1.0 - frac);
                let w1 = wn * frac;
                if w0 != 0.0 {
                    min_p = min_p.min(i0);
                    max_p = max_p.max(i0);
                    any = true;
                    contrib[n_contrib] = (i0, w0);
                    n_contrib += 1;
                }
                if w1 != 0.0 {
                    min_p = min_p.min(i1);
                    max_p = max_p.max(i1);
                    any = true;
                    contrib[n_contrib] = (i1, w1);
                    n_contrib += 1;
                }
            }
        }
        let (first, count) = if !any || (max_p - min_p) as usize >= MAX_WINDOW {
            let c = base.clamp(0, mip - 1);
            let p = if flip { mip - 1 - c } else { c };
            acc[0] = 1.0;
            (p, 1usize)
        } else {
            for &(p, w) in &contrib[..n_contrib] {
                acc[(p - min_p) as usize] += w;
            }
            let mut len = (max_p - min_p + 1) as usize;
            let mut start = 0usize;
            while start + 1 < len && acc[start] == 0.0 {
                start += 1;
            }
            while len > start + 1 && acc[len - 1] == 0.0 {
                len -= 1;
            }
            if start > 0 {
                acc.copy_within(start..len, 0);
            }
            (min_p + start as i32, len - start)
        };
        max_count = max_count.max(count);
        if count != 1 || (acc[0] - 1.0).abs() > 1e-6 {
            all_unit = false;
        }
        raw.push((first, count, acc));
    }

    let stride = 2 + max_count;
    let mut words = Vec::with_capacity(dst_len as usize * stride);
    for (first, count, acc) in raw {
        words.push(first as u32);
        words.push(count as u32);
        for w in &acc[..count] {
            words.push(w.to_bits());
        }
        words.resize(words.len() + (max_count - count), 0);
    }
    AxisTable {
        words,
        stride: stride as u32,
        all_unit,
    }
}

impl ResampleSpec {
    fn build(
        map: [f64; 4],
        upright: (u32, u32),
        box_xy: [i32; 4],
        swapped: bool,
        (kernel, halvings, turns, copy_alpha): (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let kind = super::super::kernel_kind(kernel);
        if kind == 0 || upright.0 == 0 || upright.1 == 0 {
            return None;
        }
        let spans = if swapped {
            [
                map[2].abs() * f64::from(upright.1),
                map[0].abs() * f64::from(upright.0),
            ]
        } else {
            [
                map[0].abs() * f64::from(upright.0),
                map[2].abs() * f64::from(upright.1),
            ]
        };
        if !spans[0].is_finite() || !spans[1].is_finite() || spans[0] <= 0.0 || spans[1] <= 0.0 {
            return None;
        }
        let [x0, y0, x1, y1] = box_xy;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let dst = ((x1 - x0) as u32, (y1 - y0) as u32);
        let widens = (kernel & super::super::WIDENS) != 0;
        let needed = if widens {
            let (x_whole, y_whole) = if swapped {
                (
                    axis_whole_pixels((dst.0, x0), (map[2], map[3]), upright.1, spans[0]),
                    axis_whole_pixels((dst.1, y0), (map[0], map[1]), upright.0, spans[1]),
                )
            } else {
                (
                    axis_whole_pixels((dst.0, x0), (map[0], map[1]), upright.0, spans[0]),
                    axis_whole_pixels((dst.1, y0), (map[2], map[3]), upright.1, spans[1]),
                )
            };
            !(x_whole && y_whole)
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
        let _ = 1u32.checked_shl(level)?;
        let mip_u = (upright.0 >> level).max(1);
        let mip_v = (upright.1 >> level).max(1);
        if dst.0 > max_tex || dst.1 > max_tex || mip_u > max_tex || mip_v > max_tex {
            return None;
        }
        Some(Self {
            map,
            origin: [x0, y0],
            dst,
            upright,
            spans,
            kind,
            turns,
            level,
            swapped,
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
        if level.lens != 0.0 || g.abs() > 1e-12 || h.abs() > 1e-12 {
            return None;
        }
        let aligned = b.abs() <= 1e-12 && c.abs() <= 1e-12 && a.abs() > 1e-12 && d.abs() > 1e-12;
        let swapped = a.abs() <= 1e-12 && d.abs() <= 1e-12 && b.abs() > 1e-12 && c.abs() > 1e-12;
        if !aligned && !swapped {
            return None;
        }
        let pad = level.outset.max(0.0).ceil() + 2.0;
        let ((xa, xb), (ya, yb), map) = if swapped {
            (
                (-f / c, (1.0 - f) / c),
                (-e / b, (1.0 - e) / b),
                [b, e, c, f],
            )
        } else {
            (
                (-e / a, (1.0 - e) / a),
                (-f / d, (1.0 - f) / d),
                [a, e, d, f],
            )
        };
        let x0 = ((xa.min(xb) - pad).floor() as i32).max(bounds[0]);
        let y0 = ((ya.min(yb) - pad).floor() as i32).max(bounds[1]);
        let x1 = ((xa.max(xb) + pad).ceil() as i32).min(bounds[2]);
        let y1 = ((ya.max(yb) + pad).ceil() as i32).min(bounds[3]);
        Self::build(map, upright, [x0, y0, x1, y1], swapped, how, max_tex)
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
            false,
            how,
            max_tex,
        )
    }

    fn table_key(&self) -> TableKey {
        TableKey {
            map: self.map.map(f64::to_bits),
            origin: self.origin,
            dst: self.dst,
            upright: self.upright,
            spans: self.spans.map(f64::to_bits),
            kind: self.kind,
            turns: self.turns,
            level: self.level,
            swapped: self.swapped,
        }
    }

    fn mip_xy(&self) -> (u32, u32) {
        let mip_u = (self.upright.0 >> self.level).max(1);
        let mip_v = (self.upright.1 >> self.level).max(1);
        if self.swapped {
            (mip_v, mip_u)
        } else {
            (mip_u, mip_v)
        }
    }

    fn build_tables(&self) -> (TableLayout, Vec<u32>) {
        let u_flip = self.turns == 1 || self.turns == 2;
        let v_flip = self.turns == 2 || self.turns == 3;
        let (ax_x, ax_y) = if self.swapped {
            (
                build_axis(
                    (self.dst.0, self.origin[0]),
                    (self.map[2], self.map[3]),
                    (self.upright.1, self.level, self.spans[0], self.kind, v_flip),
                ),
                build_axis(
                    (self.dst.1, self.origin[1]),
                    (self.map[0], self.map[1]),
                    (self.upright.0, self.level, self.spans[1], self.kind, u_flip),
                ),
            )
        } else {
            (
                build_axis(
                    (self.dst.0, self.origin[0]),
                    (self.map[0], self.map[1]),
                    (self.upright.0, self.level, self.spans[0], self.kind, u_flip),
                ),
                build_axis(
                    (self.dst.1, self.origin[1]),
                    (self.map[2], self.map[3]),
                    (self.upright.1, self.level, self.spans[1], self.kind, v_flip),
                ),
            )
        };
        let (mip_x, mip_y) = self.mip_xy();
        let plan = if ax_y.all_unit {
            ResamplePlan::SingleX
        } else if ax_x.all_unit {
            ResamplePlan::SingleY
        } else if u64::from(self.dst.0) * u64::from(mip_y)
            <= u64::from(mip_x) * u64::from(self.dst.1)
        {
            ResamplePlan::XFirst((self.dst.0, mip_y))
        } else {
            ResamplePlan::YFirst((mip_x, self.dst.1))
        };
        let y_offset = ax_x.words.len() as u32;
        let mut words = ax_x.words;
        words.extend_from_slice(&ax_y.words);
        let layout = TableLayout {
            x_offset: 0,
            x_stride: ax_x.stride,
            y_offset,
            y_stride: ax_y.stride,
            plan,
        };
        (layout, words)
    }

    #[cfg(test)]
    pub(super) fn plan(&self) -> ResamplePlan {
        self.build_tables().0.plan
    }

    fn pass_bytes(&self, table: [u32; 4], mode: u32, mip: u32, copy_alpha: bool) -> Vec<u8> {
        let mut out = float_bytes(&[
            self.map[0],
            self.map[1],
            self.map[2],
            self.map[3],
            f64::from(self.origin[0]),
            f64::from(self.origin[1]),
            0.0,
            0.0,
        ]);
        for v in table {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mode = mode | if self.swapped { MODE_SWAPPED } else { 0 };
        for v in [mode, mip, self.turns, u32::from(copy_alpha)] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

#[derive(Default)]
pub(in super::super) struct ResampleScratch {
    mid: Option<Texture>,
    out: Option<Texture>,
}

fn ensure_table(gpu: &Gpu, spec: &ResampleSpec) -> (TableLayout, wgpu::Buffer) {
    let key = spec.table_key();
    let pipes = gpu.blur();
    if let Some((layout, buf)) = pipes
        .resample_tables
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .map(|(layout, buf)| (*layout, buf.clone()))
    {
        return (layout, buf);
    }
    let (layout, words) = spec.build_tables();
    let bytes = vidcut_media::compute::words(&words);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut resample table"),
        size: (bytes.len().max(4)) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buf, 0, &bytes);
    pipes
        .resample_tables
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, (layout, buf.clone()));
    (layout, buf)
}

impl ResampleScratch {
    pub(in super::super) fn resample_into(
        &mut self,
        gpu: &Gpu,
        src: &wgpu::TextureView,
        to: &wgpu::TextureView,
        spec: &ResampleSpec,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let (layout, buf) = ensure_table(gpu, spec);
        let pipes = gpu.blur();
        let odd_turn = (spec.turns & 1) == 1;
        let src_read_y_x = spec.swapped ^ odd_turn;
        let src_read_y_y = (!spec.swapped) ^ odd_turn;
        let bit_y = |on: bool| if on { MODE_READ_Y } else { 0 };
        match layout.plan {
            ResamplePlan::SingleX => {
                let table = [
                    layout.x_offset,
                    layout.x_stride,
                    layout.y_offset,
                    layout.y_stride,
                ];
                let bytes = spec.pass_bytes(
                    table,
                    MODE_SINGLE | bit_y(src_read_y_x),
                    spec.level,
                    spec.copy_alpha,
                );
                let views = Views {
                    cells: Some(&buf),
                    ..Views::same(src)
                };
                draw_step(gpu, (&pipes.resample, &bytes), views, to, encoder);
            }
            ResamplePlan::SingleY => {
                let table = [
                    layout.y_offset,
                    layout.y_stride,
                    layout.x_offset,
                    layout.x_stride,
                ];
                let bytes = spec.pass_bytes(
                    table,
                    MODE_OUT_Y | MODE_SINGLE | bit_y(src_read_y_y),
                    spec.level,
                    spec.copy_alpha,
                );
                let views = Views {
                    cells: Some(&buf),
                    ..Views::same(src)
                };
                draw_step(gpu, (&pipes.resample, &bytes), views, to, encoder);
            }
            ResamplePlan::XFirst(mid_size) => {
                if self
                    .mid
                    .as_ref()
                    .is_none_or(|t| (t.texture.width(), t.texture.height()) != mid_size)
                {
                    self.mid = Some(Texture::new(gpu, mid_size));
                }
                let mid = self.mid.as_ref().expect("made above");
                let b1 = spec.pass_bytes(
                    [layout.x_offset, layout.x_stride, 0, 0],
                    bit_y(src_read_y_x),
                    spec.level,
                    false,
                );
                let v1 = Views {
                    cells: Some(&buf),
                    ..Views::same(src)
                };
                draw_step(gpu, (&pipes.resample, &b1), v1, &mid.view, encoder);
                let b2 = spec.pass_bytes(
                    [layout.y_offset, layout.y_stride, 0, 0],
                    MODE_OUT_Y | MODE_READ_Y,
                    0,
                    spec.copy_alpha,
                );
                let v2 = Views {
                    cells: Some(&buf),
                    ..Views::with(&mid.view, src)
                };
                draw_step(gpu, (&pipes.resample, &b2), v2, to, encoder);
            }
            ResamplePlan::YFirst(mid_size) => {
                if self
                    .mid
                    .as_ref()
                    .is_none_or(|t| (t.texture.width(), t.texture.height()) != mid_size)
                {
                    self.mid = Some(Texture::new(gpu, mid_size));
                }
                let mid = self.mid.as_ref().expect("made above");
                let b1 = spec.pass_bytes(
                    [layout.y_offset, layout.y_stride, 0, 0],
                    MODE_OUT_Y | bit_y(src_read_y_y),
                    spec.level,
                    false,
                );
                let v1 = Views {
                    cells: Some(&buf),
                    ..Views::same(src)
                };
                draw_step(gpu, (&pipes.resample, &b1), v1, &mid.view, encoder);
                let b2 = spec.pass_bytes(
                    [layout.x_offset, layout.x_stride, 0, 0],
                    0,
                    0,
                    spec.copy_alpha,
                );
                let v2 = Views {
                    cells: Some(&buf),
                    ..Views::with(&mid.view, src)
                };
                draw_step(gpu, (&pipes.resample, &b2), v2, to, encoder);
            }
        }
    }

    pub(in super::super) fn resample(
        &mut self,
        gpu: &Gpu,
        src: &wgpu::TextureView,
        spec: &ResampleSpec,
        encoder: &mut wgpu::CommandEncoder,
    ) -> &Texture {
        if self
            .out
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != spec.dst)
        {
            self.out = Some(Texture::new(gpu, spec.dst));
        }
        let out_view = self.out.as_ref().expect("made above").view.clone();
        self.resample_into(gpu, src, &out_view, spec, encoder);
        self.out.as_ref().expect("made above")
    }

    pub(in super::super) fn view(&self) -> Option<&wgpu::TextureView> {
        self.out.as_ref().map(|t| &t.view)
    }

    pub(in super::super) fn clear(&mut self) {
        self.mid = None;
        self.out = None;
    }
}
