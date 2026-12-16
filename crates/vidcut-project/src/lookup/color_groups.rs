use crate::model::SheetId;
use std::borrow::Cow;

use crate::error::{Error, Result};
use crate::grade::GroupGrade;
use crate::lookup::locate;
use crate::model::{ClipId, ColorGroup, Grade, Project, TrackView};

pub fn of_clip<'a>(p: &'a Project, sheet_id: &SheetId, clip: ClipId) -> Result<&'a ColorGroup> {
    let (ti, ci) = locate(p, sheet_id, clip)?;
    (p.tracks(sheet_id).at(ti).clips[ci].color_group.as_deref())
        .and_then(|g| p.color_group(g))
        .ok_or_else(|| Error::invalid(format!("{clip} is in no color group")))
}

pub fn peers(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Result<Vec<ClipId>> {
    let gid = of_clip(p, sheet_id, clip)?.id.clone();
    Ok(p.tracks(sheet_id)
        .iter()
        .filter(|t| t.kind == crate::model::TrackKind::Video)
        .flat_map(TrackView::every_clip)
        .filter(|c| {
            c.id != clip
                && c.color_group.as_deref() == Some(gid.as_str())
                && super::picture::takes_effects(c)
        })
        .map(|c| c.id)
        .collect())
}

pub fn side_of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    clip: ClipId,
    side: GroupGrade,
) -> Result<Option<Cow<'a, Grade>>> {
    Ok(crate::grade::side_shown(
        p,
        of_clip(p, sheet_id, clip)?,
        side,
        p.fps(),
    ))
}

pub fn proposed_name(p: &Project) -> String {
    let free = |name: &str| p.color_groups.iter().all(|g| g.name != name);
    let newest = p.color_groups.last().map(|g| g.name.as_str()).unwrap_or("");
    let lead = newest.trim_end_matches(|c: char| c.is_ascii_digit());
    let next = (newest[lead.len()..].parse::<u64>().ok()).and_then(|n| n.checked_add(1));
    let (lead, from) = match next {
        Some(n) => (lead.to_string(), n),
        None if newest.is_empty() => ("Group ".to_string(), 1),
        None => (format!("{newest} "), 1),
    };
    (from..)
        .map(|n| format!("{lead}{n}"))
        .find(|name| free(name))
        .expect("a free name")
}
