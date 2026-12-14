use std::path::Path;
use std::time::Instant;

use vidcut_plan::render::RenderPlan;
use vidcut_project::analysis::{WindowFlow, WindowLook};
use vidcut_project::model::WindowFind;

use vidcut_project::stabilize::{inverse, times};

use super::{
    Fit, Gray, INLIER, Matrix, Pairs, Region, SAME, Seen, fitted, gpu, pairs_from, pyramid,
    stopped, working,
};
use crate::tracking::{PART_BYTES, Reader, Shown, going};
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::frame;

pub fn name() -> &'static str {
    "window1"
}

#[derive(Debug, Clone, Copy)]
struct Finds {
    fit: Fit,
    pan: bool,
    tilt: bool,
}

impl Finds {
    fn of(finds: &[WindowFind]) -> Self {
        let has = |f| finds.contains(&f);
        let fit = match (
            has(WindowFind::Perspective),
            has(WindowFind::Zoom),
            has(WindowFind::Rotate),
        ) {
            (true, _, _) => Fit::Plane,
            (false, true, true) => Fit::Similar,
            (false, true, false) => Fit::Scale,
            (false, false, true) => Fit::Turn,
            (false, false, false) => Fit::Shift,
        };
        Self {
            fit,
            pan: has(WindowFind::Pan),
            tilt: has(WindowFind::Tilt),
        }
    }
}

enum Measurer {
    Cpu(Option<Vec<Gray>>),
    Gpu(Box<gpu::Measuring>),
}

impl Measurer {
    fn start(size: (u32, u32), on_gpu: bool) -> Result<Self> {
        Ok(match on_gpu {
            true => Self::Gpu(Box::new(gpu::Measuring::start(size)?)),
            false => Self::Cpu(None),
        })
    }

    fn step(&mut self, frame: &frame::Video, region: &Region) -> Result<Option<Pairs>> {
        match self {
            Self::Gpu(g) => Ok(match g.seen_in(frame, Some(region))? {
                Seen::First => None,
                Seen::Same => Some(Vec::new()),
                Seen::Moved(pairs) => Some(pairs),
            }),
            Self::Cpu(older) => {
                let newer = pyramid(Gray::of(frame));
                let step = (older.as_deref()).map(|before| pairs_in(before, &newer, region));
                *older = Some(newer);
                Ok(step)
            }
        }
    }
}

fn pairs_in(before: &[Gray], after: &[Gray], region: &Region) -> Pairs {
    if !region.open() {
        return Vec::new();
    }
    let holds = |x: usize, y: usize| region.holds(x, y);
    let starts = super::corners_in(&before[0], region.bounds, region.grid, holds);
    pairs_from(before, after, starts)
}

struct Walk<'a> {
    size: (u32, u32),
    region: &'a [[f64; 2]],
    middle: [f64; 2],
    finds: Finds,
    measurer: Measurer,
    now: Matrix,
}

impl Walk<'_> {
    fn next(&mut self, frame: &frame::Video) -> Result<Option<Matrix>> {
        let placed: Vec<[f64; 2]> = self.region.iter().map(|q| on(&self.now, *q)).collect();
        let region = Region::of(&placed, self.size);
        let Some(pairs) = self.measurer.step(frame, &region)? else {
            return Ok(None);
        };
        let step = self.moved(&pairs, on(&self.now, self.middle));
        self.now = flat(times(&step, &self.now));
        Ok(Some(self.now))
    }

    fn moved(&self, pairs: &Pairs, c: [f64; 2]) -> Matrix {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let unit = [
            1.0 / h,
            0.0,
            (0.5 - w / 2.0) / h,
            0.0,
            1.0 / h,
            (0.5 - h / 2.0) / h,
            0.0,
            0.0,
            1.0,
        ];
        let to_unit = |[x, y]: [f32; 2]| on(&unit, [f64::from(x), f64::from(y)]);
        let from: Vec<[f64; 2]> = pairs.iter().map(|(a, _)| to_unit(*a)).collect();
        let to: Vec<[f64; 2]> = pairs.iter().map(|(_, b)| to_unit(*b)).collect();
        let Some(m) = fitted(self.finds.fit, &from, &to, INLIER / h) else {
            return SAME;
        };
        let m = times(&times(&inverse(&unit), &m), &unit);
        let went = on(&m, c);
        let kept = [
            if self.finds.pan { went[0] } else { c[0] },
            if self.finds.tilt { went[1] } else { c[1] },
        ];
        let shift = [
            1.0,
            0.0,
            kept[0] - went[0],
            0.0,
            1.0,
            kept[1] - went[1],
            0.0,
            0.0,
            1.0,
        ];
        flat(times(&shift, &m))
    }
}

fn on(m: &Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    let z = m[6] * x + m[7] * y + m[8];
    let z = if z.abs() < 1e-9 { 1e-9 } else { z };
    [
        (m[0] * x + m[1] * y + m[2]) / z,
        (m[3] * x + m[4] * y + m[5]) / z,
    ]
}

fn flat(m: Matrix) -> Matrix {
    match m[8].abs() < 1e-12 || !m[8].is_finite() {
        true => m,
        false => m.map(|v| v / m[8]),
    }
}

fn ended(frame: i64) -> Error {
    Error::Invalid(format!("the picture of the clip ends before frame {frame}"))
}

pub fn measure(
    plan: &RenderPlan,
    look: &WindowLook,
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    source: &Path,
    on_gpu: bool,
) -> Result<WindowFlow> {
    vidcut_media::cancel::stop()?;
    let _turn = vidcut_media::turns::cpu_analysis()?;
    let size = working(plan.width, plan.height);
    let (lo, hi) = (look.frames.0.max(0), look.frames.1.min(plan.frames));
    if hi <= lo {
        return Err(Error::Invalid("the run has no frame to track".into()));
    }
    let at = look.at.clamp(lo, hi - 1);
    let ahead = if look.way.forward() { hi - at - 1 } else { 0 };
    let behind = if look.way.backward() { at - lo } else { 0 };
    let reader = Reader {
        plan,
        size,
        gpu,
        pixel: vidcut_media::ffmpeg::format::Pixel::RGB24,
    };
    let shown = Shown {
        path: source,
        started: Instant::now(),
        all: (ahead + behind).max(1) as f64,
    };
    let (kx, ky) = (
        f64::from(size.0) / f64::from(plan.width.max(1)),
        f64::from(size.1) / f64::from(plan.height.max(1)),
    );
    let to_plan = [
        1.0 / kx,
        0.0,
        0.5 / kx,
        0.0,
        1.0 / ky,
        0.5 / ky,
        0.0,
        0.0,
        1.0,
    ];
    let from_plan = inverse(&to_plan);
    let region: Vec<[f64; 2]> = look.region.iter().map(|q| on(&from_plan, *q)).collect();
    let finds = Finds::of(&look.finds);
    let middle = on(&from_plan, look.middle);
    let walk = || -> Result<Walk<'_>> {
        Ok(Walk {
            size,
            region: &region,
            middle,
            finds,
            measurer: Measurer::start(size, on_gpu)?,
            now: SAME,
        })
    };
    let mut whole = true;
    let mut after = Vec::new();
    if ahead > 0 {
        let mut walk = walk()?;
        match going(reader.run(at, at + ahead + 1))? {
            None => whole = false,
            Some(mut run) => {
                for k in 0..=ahead {
                    if vidcut_media::cancel::cancelled() {
                        whole = false;
                        break;
                    }
                    let frame = match going(run.next_frame())? {
                        None => {
                            whole = false;
                            break;
                        }
                        Some(None) => return Err(ended(at + k)),
                        Some(Some(f)) => f,
                    };
                    if let Some(m) = walk.next(&frame)? {
                        after.push(m);
                        shown.report(after.len());
                    }
                }
            }
        }
    }
    let mut before = Vec::new();
    if whole && behind > 0 {
        let mut walk = walk()?;
        let bytes = (size.0 * size.1 * 3) as usize;
        let most = (PART_BYTES / bytes.max(1)).max(2) as i64;
        let mut end = at + 1;
        'parts: while end > lo && (before.len() as i64) < behind {
            let start = (end - most).max(lo);
            let Some(part) = reader.part((start, end), |f| f.clone())? else {
                whole = false;
                break;
            };
            for f in part.iter().rev() {
                if vidcut_media::cancel::cancelled() {
                    whole = false;
                    break 'parts;
                }
                if let Some(m) = walk.next(f)? {
                    before.push(m);
                    shown.report(after.len() + before.len());
                }
            }
            end = start;
        }
    }
    if vidcut_media::cancel::cancelled() && after.is_empty() && before.is_empty() {
        return Err(stopped());
    }
    before.reverse();
    let first = at - before.len() as i64;
    let back = |m: &Matrix| flat(times(&times(&to_plan, m), &from_plan));
    let matrices = (before.iter().chain([&SAME]).chain(&after))
        .map(back)
        .collect();
    vidcut_project::debug!(
        "window",
        "{}: a window track of {} frames in {:.2} s",
        source.display(),
        before.len() + after.len() + 1,
        shown.started.elapsed().as_secs_f64()
    );
    Ok(WindowFlow {
        first,
        matrices,
        whole,
    })
}
