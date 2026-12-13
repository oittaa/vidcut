use std::path::Path;

use crate::error::{Error, Result};
use crate::model::Project;

pub const RECENT_SHOWN: usize = 10;

pub fn find(p: &Project, timeline: &str) -> Result<String> {
    let t = (p.timelines.iter().find(|t| t.id == timeline))
        .or_else(|| p.timelines.iter().find(|t| t.name == timeline))
        .ok_or_else(|| Error::not_found(format!("no timeline {timeline:?}")))?;
    Ok(t.id.clone())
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
