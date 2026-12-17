use std::path::Path;

use crate::model::{Project, TimelineId};
use vidcut_base::error::{Error, Result};

pub const RECENT_SHOWN: usize = 10;

pub fn find(p: &Project, timeline: &str) -> Result<TimelineId> {
    let id = timeline.parse::<TimelineId>().ok();
    let t = (p.timelines.iter().find(|t| Some(t.id) == id))
        .or_else(|| p.timelines.iter().find(|t| t.name == timeline))
        .ok_or_else(|| Error::not_found(format!("no timeline {timeline:?}")))?;
    Ok(t.id)
}

pub fn is_otioz(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("otioz"))
}

pub fn is_timeline_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["otio", "otioz", "otiod"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}
