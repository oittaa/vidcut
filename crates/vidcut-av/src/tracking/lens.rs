use std::path::Path;
use std::time::Instant;

use vidcut_plan::render::RenderPlan;

use super::{Reader, Shown, going};
use crate::error::{Error, Result};
use crate::lens::{estimate_luma, luma_of, working};

pub fn measure(
    plan: &RenderPlan,
    frame: i64,
    gpu: Option<&crate::hw::GpuDecoder>,
    source: &Path,
) -> Result<f64> {
    crate::cancel::stop()?;
    let _turn = crate::turns::cpu_analysis()?;
    let size = working(plan.width, plan.height);
    let reader = Reader {
        plan,
        size,
        gpu,
        pixel: crate::ffmpeg::format::Pixel::RGB24,
    };
    let at = frame.clamp(0, plan.frames.saturating_sub(1));
    if plan.frames <= 0 {
        return Err(Error::Invalid("the clip has no frame to analyze".into()));
    }
    let shown = Shown {
        path: source,
        started: Instant::now(),
        all: 1.0,
    };
    let Some(mut run) = going(reader.run(at, at + 1))? else {
        return Err(stopped());
    };
    let video = match going(run.next_frame())? {
        None => return Err(stopped()),
        Some(None) => {
            return Err(Error::Invalid(format!(
                "the picture of the clip ends before frame {at}"
            )));
        }
        Some(Some(f)) => f,
    };
    crate::cancel::stop()?;
    let (w, h, luma) = luma_of(&video);
    let d = estimate_luma(&luma, w, h);
    shown.report(1);
    Ok(d)
}

fn stopped() -> Error {
    Error::Invalid(crate::cancel::CANCELLED.into())
}
