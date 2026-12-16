use vidcut_project::error::{Error, Result};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, Project, Timed, TrackId};

pub fn check(before: &Project, sheet_id: &SheetId, after: &Project) -> Result<()> {
    if before.open_id() != after.open_id()
        || before.compound_path.len() != after.compound_path.len()
        || before.open_sheet() != *sheet_id
        || before.fps() != after.fps()
    {
        return Ok(());
    }
    let all = before.settings.position_lock;
    for old in before
        .tracks(sheet_id)
        .iter()
        .filter(|t| all || t.position_lock)
    {
        let place = old.place();
        if old
            .every_clip()
            .any(|o| moved(o, (old.id, &place), before, sheet_id, after))
        {
            return Err(Error::invalid(format!(
                "Position Lock is on for {place}: the edit would move its clips"
            )));
        }
    }
    Ok(())
}

fn moved(
    o: Timed<&Clip>,
    (track, place): (TrackId, &str),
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
    if now.id != track || now.place() != place || (n.start != o.start && n.end() != o.end()) {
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
