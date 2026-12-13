use vidcut_project::grade::Graded;
use vidcut_project::model::{Grade, TimelineSpace};

use super::blur::{self, Texture};
use super::{Gpu, Target, Wide, begin, make_target};

const COLUMNS: u32 = 8;

pub const SMALLEST: u32 = 16;

pub const LARGEST: u32 = 512;

pub const SHOT_ASPECT: (u32, u32) = (91, 44);

pub const CURVE_HIST_BINS: usize = 128;

const HIST_HEIGHT: u32 = 96;

const SAT_SCALE: f32 = 1.224_744_9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotsOf {
    Clip(String),
    Timeline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotsWanted {
    pub of: ShotsOf,
    pub height: u32,
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveHistWanted {
    pub of: ShotsOf,
    pub node: u32,
    pub output: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurveHistogramBins {
    pub rgb_y: [[f32; CURVE_HIST_BINS]; 4],
    pub hue: [f32; CURVE_HIST_BINS],
    pub sat: [f32; CURVE_HIST_BINS],
}

#[derive(Clone)]
pub(super) struct DrawPlan {
    pub(super) of: ShotsOf,
    pub(super) height: u32,
    pub(super) thumbs: bool,
    pub(super) hist: Option<(u32, bool)>,
}

struct HistPending {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    padded: u32,
    bounds: [u32; 4],
}

#[derive(Clone)]
pub struct ShotsShown {
    pub generation: u64,
    pub view: wgpu::TextureView,
    pub size: (u32, u32),
    pub cells: Vec<(u32, [u32; 4])>,
}

pub(super) struct Source {
    pub(super) view: wgpu::TextureView,
    pub(super) size: (u32, u32),
    pub(super) turn: u16,
    pub(super) aspect: f64,
    pub(super) height: u32,
    pub(super) frame: [f64; 2],
    pub(super) grade: Grade,
    pub(super) layer: Option<usize>,
}

fn shot_back([x, y, fw, fh]: [f64; 4], [fx, fy]: [f64; 2], aspect: f64) -> [f64; 8] {
    let (pw, ph) = match fx / fy > aspect {
        true => (fy * aspect, fy),
        false => (fx, fx / aspect),
    };
    let (px, py) = ((fx - pw) / 2.0, (fy - ph) / 2.0);
    let (kx, ky) = (pw / fw, ph / fh);
    [
        kx / fx,
        0.0,
        (px - 0.5 + (0.5 - x) * kx) / fx,
        0.0,
        ky / fy,
        (py - 0.5 + (0.5 - y) * ky) / fy,
        0.0,
        0.0,
    ]
}

fn shot_frame_back([x, y, fw, fh]: [f64; 4], [fx, fy]: [f64; 2], aspect: f64) -> [f64; 8] {
    let (pw, ph) = match fx / fy > aspect {
        true => (fy * aspect, fy),
        false => (fx, fx / aspect),
    };
    let (px, py) = ((fx - pw) / 2.0, (fy - ph) / 2.0);
    let (kx, ky) = (pw / fw, ph / fh);
    [
        kx / fx,
        0.0,
        (px - x * kx) / fx,
        0.0,
        ky / fy,
        (py - y * ky) / fy,
        0.0,
        0.0,
    ]
}

struct Room {
    size: (u32, u32),
    own: Texture,
    scratch: [Texture; 2],
    worked: blur::Worked,
}

struct Atlas {
    size: (u32, u32),
    wide: Wide,
    shown: Target,
    generation: u64,
}

#[derive(Default)]
pub(super) struct Shots {
    pub(super) wanted: Option<ShotsWanted>,
    drawn: Option<ShotsWanted>,
    pub(super) hist_wanted: Option<CurveHistWanted>,
    hist_drawn: Option<CurveHistWanted>,
    hist_pending: Option<HistPending>,
    hist_bins: Option<CurveHistogramBins>,
    pub(super) timeline: Option<Grade>,
    drawn_timeline: Option<Grade>,
    room: Option<Room>,
    atlas: Option<Atlas>,
    cells: Vec<(u32, [u32; 4])>,
    made: u64,
}

pub(super) fn sized(height: u32) -> u32 {
    height.clamp(SMALLEST, LARGEST)
}

fn bin_slot(v: f32) -> usize {
    let n = CURVE_HIST_BINS as isize;
    ((v * CURVE_HIST_BINS as f32).floor() as isize).clamp(0, n - 1) as usize
}

fn normalize_bins(bins: &mut [f32; CURVE_HIST_BINS]) {
    let peak = bins.iter().copied().fold(0.0f32, f32::max);
    if peak > 0.0 {
        for b in bins.iter_mut() {
            *b /= peak;
        }
    }
}

pub(crate) fn bin_curve_histogram(
    bytes: &[u8],
    (w, h, padded): (u32, u32, u32),
    [x0, y0, x1, y1]: [u32; 4],
) -> CurveHistogramBins {
    let mut rgb_y = [[0.0f32; CURVE_HIST_BINS]; 4];
    let mut hue = [0.0f32; CURVE_HIST_BINS];
    let mut sat = [0.0f32; CURVE_HIST_BINS];
    let (x0, x1) = (x0.min(w), x1.min(w));
    let (y0, y1) = (y0.min(h), y1.min(h));
    let sqrt3 = 3.0f32.sqrt();
    for y in y0..y1 {
        let row = y as usize * padded as usize;
        for x in x0..x1 {
            let at = row + x as usize * 16;
            let Some(px) = bytes.get(at..at + 16) else {
                continue;
            };
            let r = f32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            let g = f32::from_le_bytes([px[4], px[5], px[6], px[7]]);
            let b = f32::from_le_bytes([px[8], px[9], px[10], px[11]]);
            let a = f32::from_le_bytes([px[12], px[13], px[14], px[15]]);
            if a <= 0.0 || !r.is_finite() || !g.is_finite() || !b.is_finite() {
                continue;
            }
            let (r, g, b) = if a < 1.0 {
                (r / a, g / a, b / a)
            } else {
                (r, g, b)
            };
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            rgb_y[0][bin_slot(r)] += 1.0;
            rgb_y[1][bin_slot(g)] += 1.0;
            rgb_y[2][bin_slot(b)] += 1.0;
            rgb_y[3][bin_slot(luma)] += 1.0;
            let mean = (r + g + b) / 3.0;
            let (cr, cg, cb) = (r - mean, g - mean, b - mean);
            let s = (cr * cr + cg * cg + cb * cb).sqrt() * SAT_SCALE;
            sat[bin_slot(s)] += 1.0;
            if s > 1e-4 {
                let mut hv = (sqrt3 * (g - b)).atan2(2.0 * r - g - b) / std::f32::consts::TAU;
                if hv < 0.0 {
                    hv += 1.0;
                }
                hue[bin_slot(hv)] += 1.0;
            }
        }
    }
    for ch in &mut rgb_y {
        normalize_bins(ch);
    }
    normalize_bins(&mut hue);
    normalize_bins(&mut sat);
    CurveHistogramBins { rgb_y, hue, sat }
}

impl Shots {
    pub(super) fn stale(&self) -> bool {
        let timeline = self
            .wanted
            .as_ref()
            .is_some_and(|w| w.of == ShotsOf::Timeline)
            || self
                .hist_wanted
                .as_ref()
                .is_some_and(|h| h.of == ShotsOf::Timeline);
        self.wanted != self.drawn
            || self.hist_wanted != self.hist_drawn
            || (timeline && self.timeline != self.drawn_timeline)
    }

    pub(super) fn takes(&self) -> Option<DrawPlan> {
        let thumbs = self.wanted.as_ref().and_then(|w| {
            let same = |d: &ShotsWanted| d.of == w.of && d.height == w.height;
            let held = self.drawn.as_ref().is_some_and(same) && !self.cells.is_empty();
            (w.refresh || !held).then_some(w)
        });
        match (thumbs, self.hist_wanted.as_ref()) {
            (Some(w), Some(h)) if h.of == w.of => Some(DrawPlan {
                of: w.of.clone(),
                height: w.height,
                thumbs: true,
                hist: Some((h.node, h.output)),
            }),
            (Some(w), _) => Some(DrawPlan {
                of: w.of.clone(),
                height: w.height,
                thumbs: true,
                hist: None,
            }),
            (None, Some(h)) => Some(DrawPlan {
                of: h.of.clone(),
                height: HIST_HEIGHT,
                thumbs: false,
                hist: Some((h.node, h.output)),
            }),
            (None, None) => None,
        }
    }

    pub(super) fn draw(
        &mut self,
        gpu: &Gpu,
        source: Option<Source>,
        plan: &DrawPlan,
        mattes: &[blur::MatteTexture],
        colors: TimelineSpace,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        if plan.thumbs {
            self.cells.clear();
        }
        self.hist_pending = None;
        let Some(mut source) = source else {
            if plan.hist.is_some() {
                self.hist_bins = None;
            }
            return;
        };
        source.grade.on_timeline(colors);
        let Some(graded) = Graded::tapped_with_hist(&source.grade, plan.thumbs, plan.hist) else {
            if plan.hist.is_some() {
                self.hist_bins = None;
            }
            return;
        };
        let h = source.height;
        let wide = f64::from(h) * f64::from(SHOT_ASPECT.0) / f64::from(SHOT_ASPECT.1);
        let w = (wide.round() as u32).max(1);
        let (bw, bh) = (f64::from(w), f64::from(h));
        let fit = if bw / bh > source.aspect {
            let wide = bh * source.aspect;
            [(bw - wide) / 2.0, 0.0, wide, bh]
        } else {
            let tall = bw / source.aspect;
            [0.0, (bh - tall) / 2.0, bw, tall]
        };
        if self.room.as_ref().is_none_or(|r| r.size != (w, h)) {
            self.room = Some(Room {
                size: (w, h),
                own: Texture::new(gpu, (w, h)),
                scratch: [Texture::new(gpu, (w, h)), Texture::new(gpu, (w, h))],
                worked: blur::Worked::default(),
            });
        }
        let room = self.room.as_mut().expect("made above");
        let from = (&source.view, source.size, source.turn);
        blur::shot_source(gpu, from, fit, &room.own, encoder);
        let places: Vec<(u32, u32)> = if plan.thumbs {
            let count = graded.taps.len().max(1) as u32;
            let size = (count.min(COLUMNS) * w, count.div_ceil(COLUMNS) * h);
            if self
                .atlas
                .as_ref()
                .is_none_or(|a| a.size != size || a.wide.colors != colors)
            {
                self.made += 1;
                self.atlas = Some(Atlas {
                    size,
                    wide: Wide::new(gpu, size, colors),
                    shown: make_target(&gpu.device, size),
                    generation: self.made,
                });
            }
            (0..count)
                .map(|i| ((i % COLUMNS) * w, (i / COLUMNS) * h))
                .collect()
        } else {
            Vec::new()
        };
        let hist_staging = graded.hist_tap.map(|_| {
            let row = w * 16;
            let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vidcut curve histogram"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let x0 = (fit[0].ceil().max(0.0) as u32).min(w.saturating_sub(1));
            let y0 = (fit[1].ceil().max(0.0) as u32).min(h.saturating_sub(1));
            let x1 = ((fit[0] + fit[2]).floor().max(1.0) as u32).clamp(x0 + 1, w);
            let y1 = ((fit[1] + fit[3]).floor().max(1.0) as u32).clamp(y0 + 1, h);
            HistPending {
                buffer,
                size: (w, h),
                padded,
                bounds: [x0, y0, x1, y1],
            }
        });
        let shrink = [
            (f64::from(w) / source.frame[0].max(1.0)).min(1.0),
            (f64::from(h) / source.frame[1].max(1.0)).min(1.0),
        ];
        room.worked.set_frame(shrink, source.frame);
        let on_frame = vidcut_plan::place::OnFrame::plain((f64::from(w), f64::from(h)), 0);
        let room_parts = (&room.scratch, &mut room.worked, mattes);
        let into = plan.thumbs.then(|| {
            (
                &self.atlas.as_ref().expect("made above").wide.texture,
                &places[..],
            )
        });
        let hist_dest = hist_staging.as_ref().map(|p| (&p.buffer, p.padded));
        let back = shot_back(fit, source.frame, source.aspect);
        let matte_back = shot_frame_back(fit, source.frame, source.aspect);
        let how = (&graded, &back, matte_back, source.frame, &on_frame);
        blur::tapped_into(gpu, &room.own, room_parts, how, into, hist_dest, encoder);
        self.hist_pending = hist_staging;
        if plan.hist.is_some() && graded.hist_tap.is_none() {
            self.hist_bins = None;
        }
        if plan.thumbs {
            let atlas = self.atlas.as_ref().expect("made above");
            {
                let mut pass = begin(encoder, &atlas.shown.view, Some(wgpu::Color::BLACK));
                pass.set_pipeline(&gpu.screen);
                pass.set_bind_group(0, &atlas.wide.bind, &[]);
                pass.draw(0..3, 0..1);
            }
            self.cells = (graded.taps.iter().zip(&places))
                .map(|(t, &(x, y))| (t.node, [x, y, w, h]))
                .collect();
        }
    }

    pub(super) fn submitted(&mut self, gpu: &Gpu, submission: wgpu::SubmissionIndex) {
        if let Some(room) = self.room.as_mut() {
            room.worked.reset();
        }
        let Some(pending) = self.hist_pending.take() else {
            return;
        };
        let slice = pending.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        if gpu
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .is_ok()
            && rx.recv().ok().and_then(Result::ok).is_some()
            && let Ok(mapped) = slice.get_mapped_range()
        {
            self.hist_bins = Some(bin_curve_histogram(
                &mapped,
                (pending.size.0, pending.size.1, pending.padded),
                pending.bounds,
            ));
        }
    }

    pub(super) fn settle(&mut self) {
        self.drawn = self.wanted.clone();
        self.hist_drawn = self.hist_wanted.clone();
        self.drawn_timeline = self.timeline.clone();
        if self.wanted.is_none() {
            self.atlas = None;
            self.cells.clear();
        }
        if self.hist_wanted.is_none() {
            self.hist_bins = None;
            self.hist_pending = None;
        }
        if self.wanted.is_none() && self.hist_wanted.is_none() {
            self.room = None;
        }
    }

    pub(super) fn shown(&self) -> Option<ShotsShown> {
        let a = self.atlas.as_ref().filter(|_| self.wanted.is_some())?;
        Some(ShotsShown {
            generation: a.generation,
            view: a.shown.view.clone(),
            size: a.size,
            cells: self.cells.clone(),
        })
    }

    pub(super) fn curve_histogram(&self) -> Option<CurveHistogramBins> {
        self.hist_wanted
            .as_ref()
            .and_then(|_| self.hist_bins.clone())
    }

    #[cfg(test)]
    pub(super) fn wide_texture(&self) -> Option<&wgpu::Texture> {
        self.atlas.as_ref().map(|a| &a.wide.texture)
    }
}
