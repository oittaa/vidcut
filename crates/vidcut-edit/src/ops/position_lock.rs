use vidcut_base::error::{Error, Result};
use vidcut_commands::project_diff::ProjectDiff;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, Project, Timed, TrackId, TrackKind};

pub fn check(
    before: &Project,
    sheet_id: &SheetId,
    after: &Project,
    diff: &ProjectDiff,
) -> Result<()> {
    if diff.open_sheet_changed
        || diff.sheet_key_changed
        || before.open_sheet() != *sheet_id
        || before.fps() != after.fps()
    {
        return Ok(());
    }
    let sheet_diff = match sheet_id {
        SheetId::Timeline(id) => diff
            .timelines
            .modified
            .iter()
            .find(|e| e.id == *id)
            .and_then(|e| e.sheet.as_ref()),
        SheetId::Compound(id) => diff
            .compounds
            .modified
            .iter()
            .find(|e| e.id == *id)
            .and_then(|e| e.sheet.as_ref()),
        SheetId::Draft => diff.draft.as_ref(),
    };
    if sheet_diff.is_none_or(|d| !d.tracks_changed) {
        return Ok(());
    }
    let all = before.settings.position_lock;
    for old in before
        .tracks(sheet_id)
        .iter()
        .filter(|t| all || t.position_lock)
    {
        if old
            .every_clip()
            .any(|o| moved(o, (old.id, old.kind, old.number()), before, sheet_id, after))
        {
            return Err(Error::invalid(format!(
                "Position Lock is on for {}: the edit would move its clips",
                old.place()
            )));
        }
    }
    Ok(())
}

fn moved(
    o: Timed<&Clip>,
    (track, kind, number): (TrackId, TrackKind, usize),
    before: &Project,
    sheet_id: &SheetId,
    after: &Project,
) -> bool {
    let Some((at, n)) = after
        .tracks(sheet_id)
        .find(o.id)
        .zip(after.any_clip(sheet_id, o.id))
    else {
        return false;
    };
    let now = after.tracks(sheet_id).at(at.track);
    if now.id != track
        || now.kind != kind
        || now.number() != number
        || (n.start != o.start && n.end() != o.end())
    {
        return true;
    }
    if n.start != o.start || n.end() >= o.end() {
        return false;
    }
    let mut rest = o.cloned();
    rest.move_head(n.duration);
    after.tracks(sheet_id).every_clip().any(|c| {
        before.any_clip(sheet_id, c.id).is_none()
            && c.media() == o.media()
            && c.source_in == rest.source_in
            && c.start != n.end()
    })
}
