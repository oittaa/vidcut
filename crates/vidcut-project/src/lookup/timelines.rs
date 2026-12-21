use std::path::Path;

use crate::model::{Project, TimelineId, TimelineRef};
use vidcut_base::error::{Error, Result};

pub const RECENT_SHOWN: usize = 10;

pub fn find(p: &Project, timeline: &TimelineRef) -> Result<TimelineId> {
    let t = match timeline {
        TimelineRef::Id(id) => p
            .timelines
            .iter()
            .find(|t| t.id == *id)
            .or_else(|| p.timelines.iter().find(|t| id.matches_name(&t.name))),
        TimelineRef::Name(name) => p.timelines.iter().find(|t| t.name == *name),
    }
    .ok_or_else(|| Error::not_found(format!("no timeline {:?}", timeline.to_string())))?;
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

pub fn length_frames(p: &Project, id: TimelineId) -> i64 {
    p.timeline_contents()
        .find(|(t, _)| t.id == id)
        .map_or(0, |(_, s)| s.end())
}
