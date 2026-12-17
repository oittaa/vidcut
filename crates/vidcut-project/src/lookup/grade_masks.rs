use crate::lookup::grade::GradeOf;
use crate::lookup::locate;
use crate::model::Project;
use crate::model::SheetId;
use vidcut_base::error::{Error, Result};

pub const MOST_RADIUS: u32 = 5;

pub const MOST_ITERATIONS: u32 = 30;

pub const MOST_BLUR: f64 = 2000.0;

pub const MOST_POINTS: usize = 2048;

pub fn time_at(p: &Project, sheet_id: &SheetId, of: &GradeOf, frame: i64) -> Result<i64> {
    let &GradeOf::Clip(id, _) = of else {
        return Ok(frame);
    };
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let t = c.start + frame - c.content_at(c.start);
    match t >= c.start && t < c.end() {
        true => Ok(t),
        false => Err(Error::invalid(format!(
            "{id} has no frame {frame} in the timeline: its Magic Mask click is outside the clip"
        ))),
    }
}
